//! UI state and the key map: `(state, key) -> action`. Pure; the runtime executes actions.
//! Every action names its target by id (`qid`, agent id), never by row position, so a list
//! that reorders between a refresh and a keypress cannot redirect it.

use std::collections::{BTreeSet, HashMap, HashSet};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use serde::{Deserialize, Serialize};

pub use super::editor::Editor;
use super::model::{Disp, Model, Node, NodeKey, NodeRole, NoticeRow, PassItem};
use crate::commands::answer::Reply;
use crate::config::Autonomy;
use crate::ledger::QKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Tab {
    #[default]
    Brigade,
    Pass,
    Orders,
    History,
    Inspector,
}

/// The tabs as the header lists them; `1`…`5` pick by place.
pub const TABS: [Tab; 5] = [
    Tab::Brigade,
    Tab::Pass,
    Tab::Orders,
    Tab::History,
    Tab::Inspector,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Levels {
    #[default]
    All,
    One,
    /// The tenants in a strip, the picked one's tree below (spec 2026-12-14 tenant strip);
    /// the cards draw it as `All`.
    Tenants,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum View {
    #[default]
    Table,
    Cards,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Style {
    A,
    B,
    #[default]
    C,
}

impl Style {
    pub fn from_char(c: char) -> Self {
        match c.to_ascii_lowercase() {
            'a' => Style::A,
            'b' => Style::B,
            _ => Style::C,
        }
    }
}

/// The agent thread panel under the brigade: hidden to its title bar, half, or the whole body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThreadSize {
    Hide,
    #[default]
    Half,
    Full,
}

/// A brigade table column the author may hide (canvas `Main`, 2026-12-08); AGENT · TITLE
/// always shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    /// A cook's progress: tracker subtasks or its steps (was the task id column).
    Progress,
    Ctx,
    /// The model and effort of the agent's newest turn (2026-12-12).
    Model,
    Cost,
    Tok,
}

impl Col {
    /// In the table's order, left to right.
    pub const ALL: [Col; 5] = [Col::Progress, Col::Ctx, Col::Model, Col::Cost, Col::Tok];

    /// Its name in the settings.
    pub fn label(self) -> &'static str {
        match self {
            Col::Progress => "progress",
            Col::Ctx => "ctx",
            Col::Model => "model",
            Col::Cost => "$",
            Col::Tok => "tok",
        }
    }

    /// The next column left (`-1`) or right (`1`), stopping at the ends.
    fn step(self, d: isize) -> Col {
        let i = Col::ALL.iter().position(|&c| c == self).unwrap_or(0) as isize;
        Col::ALL[(i + d).clamp(0, Col::ALL.len() as isize - 1) as usize]
    }
}

/// Which hideable brigade columns show: all by default, and in a `tui.toml` written before
/// they existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Columns {
    /// `task` in a `tui.toml` written before 2026-12-10.
    #[serde(alias = "task")]
    pub progress: bool,
    pub ctx: bool,
    pub model: bool,
    pub cost: bool,
    pub tok: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            progress: true,
            ctx: true,
            model: true,
            cost: true,
            tok: true,
        }
    }
}

impl Columns {
    fn slot(&mut self, c: Col) -> &mut bool {
        match c {
            Col::Progress => &mut self.progress,
            Col::Ctx => &mut self.ctx,
            Col::Model => &mut self.model,
            Col::Cost => &mut self.cost,
            Col::Tok => &mut self.tok,
        }
    }

    pub fn shows(&self, c: Col) -> bool {
        let mut copy = *self;
        *copy.slot(c)
    }

    pub fn flip(&mut self, c: Col) {
        let s = self.slot(c);
        *s = !*s;
    }
}

/// Persisted in `<state>/tui.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Toggles {
    pub levels: Levels,
    pub view: View,
    pub style: Style,
    pub tab: Tab,
    pub thread: ThreadSize,
    /// The inspector shows every tenant in one tree (`t`), not one tenant beside the sidebar.
    pub insp_tree: bool,
    /// The inspector shows only rows that need a look (`f`).
    pub insp_problems: bool,
    /// The brigade table's columns that show (the top bar's `task ctx $ tok`).
    pub cols: Columns,
    /// Tenant groups turned off (by name): their tenants leave the brigade (the top bar's
    /// group segments, `g` then a digit). A name no longer in the config is ignored.
    pub hidden_groups: Vec<String>,
    /// Focus (`F`, the top bar's `all | needs you`): the brigade keeps the rows that need
    /// the author, their ancestors and every tenant (spec 2026-12-13 brigade focus).
    pub focus: bool,
    /// The tenants' order in the brigade (tree, one level, strip, cards), by id; tenants not
    /// in it follow in config order (the settings dialog, spec 2026-12-14 tenant strip).
    pub tenant_order: Vec<String>,
    /// How the strip draws a tenant: its three letters or its title.
    pub tenant_style: TenantStyle,
    /// The strip's picked tenant (`None`: the chef).
    pub strip_pick: Option<String>,
    /// The orders tab: cards in columns instead of the list (`v`), the picked order's details at
    /// the right instead of below (`d`), and its strip's tenant (`None`: all).
    pub orders_cards: bool,
    pub orders_right: bool,
    pub orders_pick: Option<String>,
}

/// The board settings dialog (`,`; canvas `Settings`): edited here, applied on ⏎.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub style: TenantStyle,
    /// The brigade table's columns (2026-12-15; top bar segments before).
    pub cols: Columns,
    /// Every configured tenant, in the order being edited.
    pub order: Vec<String>,
    pub at: SetAt,
}

/// Where the settings cursor is: the strip style, a table column, or a tenant in the order
/// list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetAt {
    Style,
    Col(Col),
    Order(usize),
}

impl Settings {
    /// Moves the tenant at the cursor one place up or down; the cursor follows it.
    fn shift(&mut self, i: usize, up: bool) {
        let j = if up {
            i.checked_sub(1)
        } else {
            Some(i + 1).filter(|&j| j < self.order.len())
        };
        if let Some(j) = j {
            self.order.swap(i, j);
            self.at = SetAt::Order(j);
        } else {
            self.at = SetAt::Order(i);
        }
    }
}

/// A tenant in the strip: the dot and the chip's three letters, or the title on the chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TenantStyle {
    #[default]
    Short,
    Full,
}

/// Lines PgUp / PgDn scroll the thread by.
pub const THREAD_PAGE: usize = 10;
/// Lines one wheel notch over the thread scrolls it by.
pub const THREAD_WHEEL: usize = 3;

/// One line of an agent's thread, as the board shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadRow {
    /// Sender of an incoming turn (`you`, `sous acme`, `chef`, `kitchen`); `None` otherwise.
    pub who: Option<String>,
    pub turn: crate::thread::Turn,
    pub text: String,
    pub at: String,
    /// A tool call's output (`thread::Line::detail`).
    pub detail: Option<String>,
}

/// The selected agent's thread, as last read by the worker.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadView {
    pub agent: i64,
    /// The agent has a transcript (it may still be empty).
    pub found: bool,
    pub rows: Vec<ThreadRow>,
    /// An agent kitchen reads no transcript of: its pane's screen instead of the rows.
    pub plain: Option<PlainScreen>,
}

/// A plain agent's thread (canvas `Thread` prop `plain`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlainScreen {
    pub kind: String,
    pub screen: String,
}

/// What a confirm prompt (`y` / anything else) will do.
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    Stop {
        agent: i64,
        name: String,
    },
    /// `/clear`, then the role's kitchen skill (`chef`: `/kitchen-chef`, else `/kitchen-sous`).
    Restart {
        agent: i64,
        name: String,
        chef: bool,
    },
    Autonomy {
        tenant: String,
        mode: Autonomy,
    },
    PlanReject {
        qid: i64,
    },
    Reload,
}

/// A text box (or confirm) owning the keyboard. Every box but the filter edits through an
/// `Editor`: multi-line but for an assign (`DraftKey::multiline`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Input {
    #[default]
    None,
    Filter(String),
    Answer {
        qid: i64,
        text: Editor,
    },
    Message {
        agent: i64,
        text: Editor,
    },
    /// A first message to a chef that is not running: it starts (or resumes) with it.
    Chef(Editor),
    Assign {
        tenant: String,
        text: Editor,
    },
    Comment {
        qid: i64,
        text: Editor,
    },
    /// The human's own words on a notice with options.
    Notice {
        id: i64,
        text: Editor,
    },
    /// Why a WARN is ok (or a fail): the reason the board shows.
    Triage {
        tenant: String,
        job: String,
        check: String,
        ok: bool,
        text: Editor,
    },
    Confirm(Pending),
}

impl Input {
    /// The open box's editor (none for the filter, a confirm, or no input).
    pub fn editor(&self) -> Option<&Editor> {
        match self {
            Input::Answer { text, .. }
            | Input::Notice { text, .. }
            | Input::Message { text, .. }
            | Input::Chef(text)
            | Input::Assign { text, .. }
            | Input::Comment { text, .. }
            | Input::Triage { text, .. } => Some(text),
            Input::None | Input::Filter(_) | Input::Confirm(_) => None,
        }
    }

    /// Whom the box writes to: the key its draft is kept under (none for the filter or a
    /// confirm).
    pub fn draft_key(&self) -> Option<DraftKey> {
        Some(match self {
            Input::Answer { qid, .. } => DraftKey::Answer(*qid),
            Input::Message { agent, .. } => DraftKey::Message(*agent),
            Input::Chef(_) => DraftKey::Chef,
            Input::Assign { tenant, .. } => DraftKey::Assign(tenant.clone()),
            Input::Comment { qid, .. } => DraftKey::Comment(*qid),
            Input::Notice { id, .. } => DraftKey::Notice(*id),
            Input::Triage {
                tenant,
                job,
                check,
                ok,
                ..
            } => DraftKey::Triage(format!("{tenant}/{job}/{check}"), *ok),
            Input::None | Input::Filter(_) | Input::Confirm(_) => return None,
        })
    }

    fn editor_mut(&mut self) -> Option<&mut Editor> {
        match self {
            Input::Answer { text, .. }
            | Input::Notice { text, .. }
            | Input::Message { text, .. }
            | Input::Chef(text)
            | Input::Assign { text, .. }
            | Input::Comment { text, .. }
            | Input::Triage { text, .. } => Some(text),
            Input::None | Input::Filter(_) | Input::Confirm(_) => None,
        }
    }
}

/// The addressee of a text box: a box closed with Esc keeps its text under this key until
/// the box is opened again for the same addressee (canvas `Thread`, prop `input = draft kept`).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum DraftKey {
    Answer(i64),
    Message(i64),
    Chef,
    Assign(String),
    Comment(i64),
    /// `tenant/job/check` and ok or fail.
    Triage(String, bool),
    Notice(i64),
}

impl DraftKey {
    /// Its box keeps line breaks; only an assign (a task id and a note) is one line.
    pub fn multiline(&self) -> bool {
        !matches!(self, DraftKey::Assign(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Focus(i64),
    Answer {
        qid: i64,
        reply: Reply,
    },
    Open(i64),
    Delegate(i64),
    /// An undelivered `ask` answer: send it again, or close the question.
    ResendAsk(i64),
    DropAsk(i64),
    Snooze(i64),
    /// The human read a notice; or chose an option of it, wrote a text, or both.
    NoticeRead(i64),
    NoticeAnswer {
        id: i64,
        option: Option<u8>,
        text: Option<String>,
    },
    /// The human is done with an order; wants it in the tracker instead; takes either back.
    OrderClose(i64),
    OrderToTask(i64),
    OrderReopen(i64),
    Message {
        agent: i64,
        text: String,
    },
    /// Save the clipboard's image to a file for the box of this addressee: its text carries
    /// the path, which the agent reads (every box alike, as Claude Code pastes an image).
    SaveImage(DraftKey),
    /// Write to the chef, starting or resuming it first if it is not running.
    Chef(String),
    NudgeRetro(i64),
    Stop(i64),
    /// `/compact` for a resting agent with a pane (chef, sous, cook).
    Compact(i64),
    /// A fresh context for the chef or a sous: `/clear`, then its kitchen skill.
    Restart(i64),
    StartSous(String),
    Assign {
        tenant: String,
        task: String,
        note: Option<String>,
    },
    Autonomy {
        tenant: String,
        mode: Autonomy,
    },
    PlanApprove {
        qid: i64,
        items: Vec<u32>,
    },
    PlanReturn {
        qid: i64,
        comment: String,
    },
    PlanReject {
        qid: i64,
    },
    PlanDeliver(i64),
    /// Inspector: run a job now, pause / resume it, ack a check, open a run directory.
    RunJob {
        tenant: String,
        job: String,
    },
    /// Pause or resume `kitchen jobs pause` target: `*`, a tenant, `t/job` or `t/job/check`.
    Pause {
        target: String,
        pause: bool,
    },
    AckCheck {
        tenant: String,
        job: String,
        check: String,
    },
    /// Hand `t/job` (its failing checks) or `t/job/check` to the tenant's sous now.
    HandToSous {
        target: String,
    },
    /// Triage a WARN: ok (the run counts as PASS) or fail (the ladder starts), with why.
    Triage {
        tenant: String,
        job: String,
        check: String,
        ok: bool,
        why: String,
    },
    OpenRun {
        tenant: String,
        path: String,
    },
    /// Open a subtask's tracker page in the browser (an http(s) URL, checked again on use).
    OpenUrl(String),
    /// Put a thread turn's text on the clipboard.
    Copy(String),
    /// Rebuild and restart kitchen (the plugin's reload action).
    Reload,
    Quit,
}

/// The right panel's tabs for an agent: its question while one is on the pass (not merely a
/// red row), and its subtasks when the list has items or an error.
pub fn side_tabs(m: &Model, n: &Node) -> Vec<SideTab> {
    let mut tabs = vec![];
    if n.agent_id
        .is_some_and(|a| m.pass.iter().any(|r| r.agent_id == a))
    {
        tabs.push(SideTab::Question);
    }
    if m.subtasks_of(n)
        .is_some_and(|l| !l.items.is_empty() || l.error.is_some())
    {
        tabs.push(SideTab::Tasks);
    }
    if m.steps_of(n).is_some() {
        tabs.push(SideTab::Steps);
    }
    tabs
}

/// The flat subtask rows of a cook node, in display order (empty without a list).
pub fn subtask_rows(m: &Model, n: &Node) -> Vec<crate::subtasks::FlatRow> {
    match (m.subtasks_of(n), n.task_id.as_deref()) {
        (Some(l), Some(root)) => crate::subtasks::flatten(root.trim(), &l.items),
        _ => vec![],
    }
}

/// What the right panel beside the thread shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideTab {
    /// The agent's open question on the pass.
    Question,
    /// The subtasks of a cook's task.
    Tasks,
    /// The steps of a cook's task (`kitchen steps`).
    Steps,
}

/// Something on screen a click can land on. Recorded by the view while drawing.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Tab(Tab),
    /// Header segments (brigade tab): levels, view, card style.
    Levels(Levels),
    /// A strip item (`None`: the chef): picks it.
    Strip(Option<String>),
    /// Settings dialog: a strip style's radio, a table column's checkbox, a tenant row, its
    /// `↑` / `↓` (up: true), save, cancel.
    SetStyle(TenantStyle),
    SetCol(Col),
    SetRow(usize),
    SetMove(usize, bool),
    SetSave,
    SetCancel,
    /// The brigade's `all | needs you` segments: focus off or on.
    Focus(bool),
    /// A tenant group's segment: shows or hides the group's tenants in the brigade.
    Group(String),
    View(View),
    Style(Style),
    ThreadSize(ThreadSize),
    /// A brigade row or card.
    Row(NodeKey),
    /// `checks ✕ 2` in a tenant's row: the inspector tab on that tenant.
    Checks(String),
    /// A pass item: in the pass list or in the pass beside the table.
    PassRow(i64),
    /// An answer option of a dialog (1-based, as its key).
    PassOption {
        qid: i64,
        n: u8,
    },
    /// A notice in the pass list, one of its options (1-based), and its text (for the wheel).
    NoticeRow(i64),
    NoticeOption {
        id: i64,
        n: u8,
    },
    NoticeBody,
    /// A link: a click opens it in the browser.
    Url(String),
    /// The pass's buttons and its answer line, acting on the selected item as their key
    /// (`i`, `o`, `s`, `z`, `⏎`).
    PassKey(char),
    PlanItem {
        qid: i64,
        idx: u32,
    },
    HistoryRow(usize),
    /// Orders: a row or a card, a strip item (`None`: all), the two switches (cards; details at
    /// the right), a button acting as its key, and the details (for the wheel).
    OrderRow(i64),
    OrderTenant(Option<String>),
    OrdersCards(bool),
    OrdersRight(bool),
    OrderKey(char),
    OrderBody,
    /// Inspector: a tenant in the list, a row of the job table.
    InspTenant(String),
    /// A row of the job table (or the tree), by key: a click acts on the row drawn there even
    /// if the list changed since.
    InspRow(super::inspector::RowKey),
    /// Inspector buttons that act as their key (`r`, `p`, `P`, `a`), and pause all.
    InspKey(char),
    /// The top bar's `by tenant` / `tree` segments: the inspector's mode to show.
    InspTree(bool),
    InspPauseAll,
    /// Inspector: the `▸` / `▾` of a job row (folds it), the `all` / `problems` switch.
    InspFold(super::inspector::RowKey),
    InspView(bool),
    /// The `F1 help` hint.
    Help,
    /// The `F5 reload` hint.
    Reload,
    /// The thread title's session buttons, acting as their key: `C` compact, `R` restart.
    Session(char),
    /// The right panel's tabs, its subtask rows (index into `subtasks::flatten`'s output) and
    /// the list area (for the wheel).
    SideTab(SideTab),
    SubtaskRow(usize),
    SubtaskList,
    /// The thread's input box: a click writes, as `i` does.
    WriteBox,
    /// The box open for writing: a click in it leaves it open, one elsewhere closes it.
    OpenBox,
    /// A run of tool calls in the thread (its `tool_run_key`): a click folds or unfolds it.
    ToolRun(String),
    /// A tool call with an output (its `tool_run_key`): a click shows or hides the output.
    ToolOutput(String),
    /// The thread's conversation area (for the wheel).
    ThreadText,
    /// A said turn in the thread, its text as written: a double click copies it (the board
    /// holds the mouse, so the terminal cannot select it). Shared: every row of the turn
    /// carries it, every frame.
    Turn(std::rc::Rc<str>),
}

/// What names a run of tool calls across redraws: its first call's time and text.
pub fn tool_run_key(first: &ThreadRow) -> String {
    format!("{}|{}", first.at, first.text)
}

impl App {
    /// Scroll the thread `by` lines up (toward older) or down, within what the last frame
    /// could show: past the oldest line it stops, and the way back moves at once.
    pub fn scroll_thread(&mut self, up: bool, by: usize) {
        let max = self.thread_max.get().unwrap_or(usize::MAX);
        let cur = self.thread_scroll.min(max);
        self.thread_scroll = if up {
            cur.saturating_add(by).min(max)
        } else {
            cur.saturating_sub(by)
        };
    }

    /// Whether the run of tool calls keyed `key` is drawn unfolded.
    pub fn tool_run_open(&self, key: &str) -> bool {
        self.tools_open != self.tool_runs.contains(key)
    }
}

/// Clickable areas of the last drawn frame. When areas overlap, the one added last (drawn
/// on top, e.g. a row inside a card) wins.
#[derive(Debug, Clone, Default)]
pub struct Hits(Vec<(ratatui::layout::Rect, Target)>);

impl Hits {
    pub fn add(&mut self, r: ratatui::layout::Rect, t: Target) {
        self.0.push((r, t));
    }

    pub fn at(&self, x: u16, y: u16) -> Option<&Target> {
        self.hit(x, y).map(|(_, t)| t)
    }

    /// The target at a point and the area it covers.
    pub fn hit(&self, x: u16, y: u16) -> Option<(ratatui::layout::Rect, &Target)> {
        let p = ratatui::layout::Position { x, y };
        self.0
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(r, t)| (*r, t))
    }
}

/// A decision on a pass question on its way (canvas `Pass` prop `sent`): from the click until
/// a model loaded after its outcome. The ledger closes an answered question at once, so the
/// row is kept here and put back into every model until then.
#[derive(Debug, Clone)]
pub struct Sent {
    row: super::model::PassRow,
    question: crate::ledger::Question,
    /// Its place in the queue.
    at: usize,
    /// It is typed into the asking agent's pane, which has to take it.
    pub to_agent: bool,
    /// What was sent, as the board shows it.
    pub what: String,
    /// When the act was over, well or not.
    settled: Option<chrono::DateTime<chrono::Utc>>,
}

impl Act {
    /// The pass question this act decides; one at a time goes for each.
    pub fn decides(&self) -> Option<i64> {
        match self {
            Act::Answer { qid, .. }
            | Act::Delegate(qid)
            | Act::ResendAsk(qid)
            | Act::DropAsk(qid)
            | Act::Snooze(qid)
            | Act::PlanApprove { qid, .. }
            | Act::PlanReturn { qid, .. }
            | Act::PlanReject { qid }
            | Act::PlanDeliver(qid) => Some(*qid),
            _ => None,
        }
    }

    /// The item of the pass this act settles: one act at a time goes for each.
    pub fn settles(&self) -> Option<PassItem> {
        match self {
            Act::NoticeRead(id) | Act::NoticeAnswer { id, .. } => Some(PassItem::Notice(*id)),
            _ => self.decides().map(PassItem::Question),
        }
    }

    /// A decision in the words of the pass: the option's key and label, the typed text.
    fn said(&self, q: &crate::ledger::Question) -> String {
        let option = |n: &u8| {
            let label = usize::from(*n)
                .checked_sub(1)
                .and_then(|i| q.options.get(i))
                .map_or("", |o| o.split_once(" — ").map_or(o.as_str(), |(l, _)| l));
            format!("{n} {label}")
        };
        match self {
            Act::Answer { reply, .. } => match reply {
                Reply::Option(n) => option(n),
                Reply::Text(t) => t.clone(),
                Reply::Many { options, text } => options
                    .iter()
                    .map(option)
                    .chain(text.clone())
                    .collect::<Vec<_>>()
                    .join(" · "),
            },
            Act::Delegate(_) => "let the sous decide".into(),
            Act::ResendAsk(_) => "resend the answer to the agent".into(),
            Act::DropAsk(_) => "drop the answer".into(),
            Act::Snooze(_) => "snooze 30m".into(),
            Act::PlanApprove { items, .. } => format!("approve {} checked", items.len()),
            Act::PlanReturn { comment, .. } => format!("return: {comment}"),
            Act::PlanReject { .. } => "reject the plan".into(),
            Act::PlanDeliver(_) => "resend the decision to the sous".into(),
            _ => String::new(),
        }
    }
}

impl App {
    /// About to send `act`. False when a decision on the same question is still on its way:
    /// this one must not go (a second click).
    pub fn mark_sent(&mut self, act: &Act, m: &Model) -> bool {
        if let Some(PassItem::Notice(id)) = act.settles() {
            if self.notices_sent.contains_key(&id) {
                return false;
            }
            self.notices_sent.insert(id, None);
            return true;
        }
        let Some(qid) = act.decides() else {
            return true;
        };
        if self.sent.contains_key(&qid) {
            return false;
        }
        let at = m.pass.iter().position(|r| r.qid == qid);
        if let (Some(at), Some(q)) = (at, m.questions.get(&qid)) {
            let sent = Sent {
                row: m.pass[at].clone(),
                question: q.clone(),
                at,
                to_agent: matches!(act, Act::Answer { .. })
                    && matches!(q.kind, QKind::Dialog | QKind::Multi),
                what: act.said(q),
                settled: None,
            };
            self.sent.insert(qid, sent);
        }
        true
    }

    /// The decision on `qid` on its way, if any.
    pub fn sent(&self, qid: i64) -> Option<&Sent> {
        self.sent.get(&qid)
    }

    /// The act that decided `qid` is over: the first model loaded after `at` tells the outcome.
    pub fn settle_sent(&mut self, qid: i64, at: chrono::DateTime<chrono::Utc>) {
        if let Some(s) = self.sent.get_mut(&qid) {
            s.settled = Some(at);
        }
    }

    /// The human's word on notice `id` is on its way.
    pub fn notice_sent(&self, id: i64) -> bool {
        self.notices_sent.contains_key(&id)
    }

    /// `settle_sent` for a notice.
    pub fn settle_notice(&mut self, id: i64, at: chrono::DateTime<chrono::Utc>) {
        if let Some(s) = self.notices_sent.get_mut(&id) {
            *s = Some(at);
        }
    }

    /// The selected item of the pass.
    pub fn pass_at(&self) -> Option<PassItem> {
        self.sel_pass
            .map(PassItem::Question)
            .or(self.sel_notice.map(PassItem::Notice))
    }

    fn pick_pass(&mut self, item: Option<PassItem>) {
        (self.sel_pass, self.sel_notice) = match item {
            Some(PassItem::Question(q)) => (Some(q), None),
            Some(PassItem::Notice(n)) => (None, Some(n)),
            None => (None, None),
        };
    }

    /// The selected notice, when the pass's selection is one.
    pub fn notice<'a>(&self, m: &'a Model) -> Option<&'a NoticeRow> {
        let Some(PassItem::Notice(id)) = self.pass_at() else {
            return None;
        };
        m.notices.iter().find(|n| n.notice.id == id)
    }

    /// How far the selected notice's text is scrolled: another notice starts at its top.
    pub fn notice_scroll(&self) -> usize {
        match (self.sel_notice, self.notice_scroll) {
            (Some(id), (of, by)) if id == of => by,
            _ => 0,
        }
    }

    fn scroll_notice(&mut self, up: bool, by: usize) {
        let Some(id) = self.sel_notice else { return };
        let max = self.notice_max.get();
        let cur = self.notice_scroll().min(max);
        let to = if up {
            cur.saturating_sub(by)
        } else {
            (cur + by).min(max)
        };
        self.notice_scroll = (id, to);
    }

    /// How far the selected order's details are scrolled: another order starts at its top.
    pub fn order_scroll(&self) -> usize {
        match (self.sel_order, self.order_scroll) {
            (Some(id), (of, by)) if id == of => by,
            _ => 0,
        }
    }

    pub fn scroll_order(&mut self, up: bool, by: usize) {
        let Some(id) = self.sel_order else { return };
        let max = self.order_max.get();
        let cur = self.order_scroll().min(max);
        let to = if up {
            cur.saturating_sub(by)
        } else {
            (cur + by).min(max)
        };
        self.order_scroll = (id, to);
    }

    /// Before a new model is shown: let go of the decisions whose outcome it knows, put the
    /// rows of the others back. A question gone while selected hands the selection to its
    /// agent's next one (a multi-question dialog's next tab).
    pub fn hold_sent(&mut self, m: &mut Model) {
        // A settled notice is gone from the model (or, after an error, unread again).
        self.notices_sent
            .retain(|_, at| at.is_none_or(|t| m.now < t));
        let mut over: Vec<(i64, i64)> = vec![];
        self.sent.retain(|qid, s| {
            let known = s.settled.is_some_and(|t| m.now >= t);
            if known {
                over.push((*qid, s.row.agent_id));
            }
            !known
        });
        for (qid, agent) in over {
            if self.sel_pass == Some(qid)
                && !m.pass.iter().any(|r| r.qid == qid)
                && let Some(next) = m.pass.iter().find(|r| r.agent_id == agent)
            {
                self.sel_pass = Some(next.qid);
            }
        }
        let mut held: Vec<&Sent> = self
            .sent
            .values()
            .filter(|s| !m.pass.iter().any(|r| r.qid == s.row.qid))
            .collect();
        held.sort_by_key(|s| s.at);
        for s in held {
            m.pass.insert(s.at.min(m.pass.len()), s.row.clone());
            m.questions
                .entry(s.row.qid)
                .or_insert_with(|| s.question.clone());
        }
    }
}

/// Two clicks on the same target within this time are a double click.
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Debug, Clone, Default)]
pub struct App {
    pub toggles: Toggles,
    /// The F1 key reference is open.
    pub help: bool,
    /// The board settings dialog is open (`,`).
    pub settings: Option<Settings>,
    /// F12: show every raw mouse event in the status line (to see what the terminal sends).
    pub mouse_debug: bool,
    /// `y`: the mouse goes to the terminal (Herdr) to select and copy text; `y` / Esc back.
    pub select: bool,
    /// Cards per grid row in the last drawn cards view (set by the view), for ↑↓ by rows.
    pub grid_cols: std::cell::Cell<usize>,
    /// The selected agent's thread and how many lines it is scrolled up from the newest.
    pub thread: Option<ThreadView>,
    pub thread_scroll: usize,
    /// How far the thread can scroll in the last drawn frame (set by the view; `None` before
    /// the first), so PgUp and the wheel stop at the oldest line.
    pub thread_max: std::cell::Cell<Option<usize>>,
    /// Runs of tool calls are drawn unfolded (`f`), and the runs a click flipped from that
    /// (keyed by `tool_run_key` of their first call; cleared with another agent or `f`).
    pub tools_open: bool,
    pub tool_runs: std::collections::HashSet<String>,
    /// Calls whose output is shown (same key; cleared with another agent).
    pub tool_outs: std::collections::HashSet<String>,
    /// The right panel's tab the user picked (`None`: the default for the agent) and how far
    /// its subtask list is scrolled. Both reset when another agent is selected.
    pub side: Option<SideTab>,
    pub sub_scroll: usize,
    /// How far the subtask list can scroll in the last drawn frame (set by the view), so the
    /// wheel stops at the end.
    pub sub_max: std::cell::Cell<usize>,
    /// The brigade's first row on screen (rows of cards in the card view) and how far it can
    /// go, both as of the last drawn frame (set by the view, which keeps the selection visible).
    pub brigade_top: std::cell::Cell<usize>,
    pub brigade_max: std::cell::Cell<usize>,
    /// The pass queue's first card on screen as of the last drawn frame (set by the view, which
    /// keeps the selected card visible).
    pub pass_top: std::cell::Cell<usize>,
    /// The wheel scrolled the brigade while this row was selected: the view may leave it off
    /// screen until a key or another selection.
    brigade_free: Option<NodeKey>,
    last_click: Option<(Target, std::time::Instant)>,
    /// Where the mouse is (column, row), from the terminal's motion events.
    pub hover: Option<(u16, u16)>,
    pub sel_brigade: Option<NodeKey>,
    /// The question selected on the pass; it goes before `sel_notice` (`pass_at`), so setting
    /// it alone selects it.
    pub sel_pass: Option<i64>,
    pub sel_notice: Option<i64>,
    /// How far a notice's text is scrolled (its number, rows), and how far it can be in the
    /// last drawn frame (set by the view).
    notice_scroll: (i64, usize),
    pub notice_max: std::cell::Cell<usize>,
    /// The selected order, and its place in the shown list, to land nearby when it leaves.
    pub sel_order: Option<i64>,
    last_order_idx: usize,
    /// When the selected order last left the board and its neighbour took the selection: the
    /// second half of a double press must not act on that one.
    pub order_moved: Option<std::time::Instant>,
    /// Orders closed or sent to a task from this board, the last one on top (`u`).
    pub order_undo: Vec<i64>,
    /// How far an order's details are scrolled (its number, rows), how far they can be in the
    /// last drawn frame, and the list's first row (or the column's first card) there.
    order_scroll: (i64, usize),
    pub order_max: std::cell::Cell<usize>,
    pub orders_top: std::cell::Cell<usize>,
    pub sel_history: usize,
    /// Inspector: the selected tenant and row of its job table.
    pub sel_insp_tenant: Option<String>,
    pub sel_insp_row: usize,
    /// Inspector jobs folded or opened by hand (tenant, job) → open; the rest follow
    /// `inspector::shown` (folded when every check passes).
    pub insp_open: HashMap<(String, String), bool>,
    /// Tenants folded or opened by hand in the tree; the rest open when anything is bad.
    pub insp_open_tenant: HashMap<String, bool>,
    /// The selected row's key: after a model refresh the selection finds its row again.
    pub sel_insp_key: Option<super::inspector::RowKey>,
    /// One-level mode: the path of drilled-into nodes.
    pub drill: Vec<NodeKey>,
    pub collapsed: HashSet<NodeKey>,
    /// At-rest rows opened by hand (`NodeKey::Rest`): they start folded.
    rest_open: HashSet<NodeKey>,
    /// Tenants without a sous already seen: they start folded once (canvas `Main`: an idle
    /// sous shows `▸`), and a hand-unfolded one stays open.
    folded_once: HashSet<NodeKey>,
    /// Plan items left unchecked, by plan qid (everything starts checked).
    pub plan_unchecked: HashMap<i64, BTreeSet<u32>>,
    /// Options checked on the board, by multi qid (nothing starts checked; the pane is
    /// touched only when they are sent).
    pub multi_on: HashMap<i64, BTreeSet<u8>>,
    /// Decisions on their way, by question.
    sent: HashMap<i64, Sent>,
    /// Notices whose reading or answer is on its way, and when that act was over.
    notices_sent: HashMap<i64, Option<chrono::DateTime<chrono::Utc>>>,
    pub input: Input,
    /// Text of boxes closed with Esc, by addressee; the open box holds its own.
    drafts: HashMap<DraftKey, Editor>,
    /// Text put aside with Ctrl+S while another goes first, by addressee; the next send
    /// brings it back into the box (or its draft, when the box cannot stay open).
    stashes: HashMap<DraftKey, Editor>,
    pub filter: String,
    pub status: String,
    /// Last terminal lines of the asker, tagged with the question they were read for.
    pub screen: Option<(i64, String)>,
    /// `g` was pressed on the brigade tab: the next digit toggles a tenant group.
    pub pending_g: bool,
    /// Last selected row index per list, to land nearby when the selection disappears.
    last_brigade_idx: usize,
    last_pass_idx: usize,
}

/// A brigade row: a node (children stripped) at its depth in the shown tree.
#[derive(Debug, Clone, PartialEq)]
pub struct VisRow {
    pub depth: usize,
    pub node: Node,
    pub has_children: bool,
    /// Its children are shown below it (`▾`); a node with children and this false is folded
    /// (`▸`).
    pub open: bool,
    /// A tenant row draws its summary in place of its title and rolls its columns up
    /// (folded, in focus mode, in one-level mode).
    pub summary: bool,
    /// The head row of one-level mode: the level itself (`▴`; ⏎ goes up).
    pub head: bool,
    /// A tenant row's summary (`Model::summary`); `None` on other rows.
    pub tally: Option<super::model::Summary>,
    /// Something below this row works or waits (a calm tenant has nothing).
    pub busy_below: bool,
    /// The tenant whose block the row is in (tree and strip modes of the table): its color
    /// runs down the left edge.
    pub rail: Option<String>,
    /// An empty line stands before this row: a block starts here, or the one above ended.
    pub gap: bool,
    /// The at-rest row's cooks: each one's state and the lead of its name.
    pub rest: Vec<(Disp, String)>,
}

/// Whether anything under `n` works or waits.
fn busy_under(n: &Node) -> bool {
    n.children
        .iter()
        .any(|c| matches!(c.disp, Disp::Working | Disp::Waiting) || busy_under(c))
}

/// A cook nothing is asked of and nothing works under: it may fold into the at-rest row.
fn at_rest(n: &Node) -> bool {
    n.role == NodeRole::Cook
        && matches!(n.disp, Disp::Idle | Disp::Done | Disp::Asleep)
        && !n.needs
        && n.needs_below == 0
        && !busy_under(n)
}

/// A tenant as its block draws it (spec 2026-12-28 tenant blocks): its cooks by state (hire
/// order within one), two or more calm ones under a `Rest` node, its inspector row only while
/// it needs the author (the header's `checks` says the rest). The selected cook is not folded
/// away: its thread would go with it. A text filter shows every match unfolded.
fn arrange(app: &App, mut tenant: Node) -> Node {
    let filtering = !app.filter.trim().is_empty();
    let id = tenant.tenant.clone().unwrap_or_default();
    let rank = |n: &Node| match n.disp {
        _ if n.needs || n.needs_below > 0 => 0,
        _ if n.role != NodeRole::Cook => 6,
        Disp::Waiting => 0,
        Disp::Failed => 1,
        Disp::Working => 2,
        Disp::Unread => 3,
        _ if busy_under(n) => 2,
        Disp::Idle | Disp::Asleep => 4,
        Disp::Done => 5,
    };
    let mut kids = std::mem::take(&mut tenant.children);
    kids.retain(|n| n.role != NodeRole::Inspector || n.needs || filtering);
    kids.sort_by_key(rank);
    if !filtering {
        let open = app.rest_open.contains(&NodeKey::Rest(id.clone()));
        let selected = |n: &Node| {
            app.sel_brigade
                .as_ref()
                .is_some_and(|k| find(n, k).is_some())
        };
        let folds = |n: &Node| at_rest(n) && (open || !selected(n));
        if kids.iter().filter(|n| folds(n)).count() > 1 {
            let (calm, mut rows): (Vec<_>, Vec<_>) = kids.into_iter().partition(folds);
            rows.push(super::model::rest_node(&id, calm));
            kids = rows;
        }
    }
    tenant.children = kids;
    tenant
}

/// The tree as the table's tree and strip modes draw it: every tenant arranged.
fn block_tree(app: &App, mut tree: Node) -> Node {
    if is_tenant(&tree) {
        return arrange(app, tree);
    }
    tree.children = std::mem::take(&mut tree.children)
        .into_iter()
        .map(|c| if is_tenant(&c) { arrange(app, c) } else { c })
        .collect();
    tree
}

/// Marks the empty lines between blocks: before a tenant with rows under it and after its
/// last row; tenants of one row each stand together.
fn mark_gaps(rows: &mut [VisRow]) {
    let mut after_block = false;
    for i in 0..rows.len() {
        if rows[i].depth != 1 {
            continue;
        }
        let block = is_tenant(&rows[i].node) && rows.get(i + 1).is_some_and(|n| n.depth > 1);
        rows[i].gap = block || after_block;
        after_block = block;
    }
}

fn find<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
    if &n.key == key {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, key))
}

fn parent_of<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
    if n.children.iter().any(|c| &c.key == key) {
        return Some(n);
    }
    n.children.iter().find_map(|c| parent_of(c, key))
}

fn is_tenant(n: &Node) -> bool {
    matches!(n.role, NodeRole::Sous | NodeRole::Tenant)
}

fn row(depth: usize, n: &Node, open: bool, m: &Model) -> VisRow {
    // A cook's name leads with its task number, a scheduled one's with its job.
    let lead = |n: &Node| n.name.split(' ').next().unwrap_or_default().to_string();
    let has_children = !n.children.is_empty();
    let tenant = matches!(n.role, NodeRole::Sous | NodeRole::Tenant);
    VisRow {
        depth,
        node: Node {
            children: vec![],
            ..n.clone()
        },
        has_children,
        open: has_children && open,
        summary: false,
        head: false,
        tally: tenant.then(|| m.summary(n)),
        busy_below: busy_under(n),
        rail: None,
        gap: false,
        rest: match n.role {
            NodeRole::Rest => n.children.iter().map(|c| (c.disp, lead(c))).collect(),
            _ => vec![],
        },
    }
}

/// The tree without the tenants of the groups turned off (the chef and ungrouped tenants
/// always stay).
fn grouped_tree(app: &App, m: &Model) -> Node {
    let hidden = |n: &Node| {
        n.tenant
            .as_deref()
            .and_then(|t| m.group_of(t))
            .is_some_and(|g| app.toggles.hidden_groups.iter().any(|h| h == g))
    };
    let mut children: Vec<Node> = m
        .tree
        .children
        .iter()
        .filter(|c| !hidden(c))
        .cloned()
        .collect();
    order_tenants(&mut children, &app.toggles.tenant_order);
    Node {
        children,
        ..m.tree.clone()
    }
}

/// Puts the tenant nodes among `nodes` in `order` (ids), those not in it after them in their
/// own order; other nodes (the chef's commis, its jobs) keep their places.
fn order_tenants(nodes: &mut [Node], order: &[String]) {
    if order.is_empty() {
        return;
    }
    let slots: Vec<usize> = (0..nodes.len()).filter(|&i| is_tenant(&nodes[i])).collect();
    let mut tenants: Vec<Node> = slots.iter().map(|&i| nodes[i].clone()).collect();
    let rank = |n: &Node| {
        n.tenant
            .as_deref()
            .and_then(|t| order.iter().position(|o| o == t))
            .unwrap_or(usize::MAX)
    };
    tenants.sort_by_key(rank);
    for (i, t) in slots.into_iter().zip(tenants) {
        nodes[i] = t;
    }
}

/// The tree being shown: without hidden groups, then filtered by text.
pub fn shown_tree(app: &App, m: &Model) -> Option<Node> {
    super::model::filter_tree(&grouped_tree(app, m), &app.filter)
}

/// The brigade rows in display order: the whole (filtered) tree with collapsed subtrees
/// folded, or in one-level mode the children of the drilled node.
pub fn visible(app: &App, m: &Model) -> Vec<VisRow> {
    let Some(tree) = shown_tree(app, m) else {
        return vec![];
    };
    match app.toggles.levels {
        Levels::One => {
            // Like a folder (spec 2026-12-13): the level itself heads it (⏎ goes up), its
            // children follow one step in; tenants read their summaries.
            let base = app
                .drill
                .last()
                .and_then(|k| find(&tree, k))
                .unwrap_or(&tree);
            let mut head = row(0, base, true, m);
            head.head = true;
            head.summary = is_tenant(base);
            let focus = app.focus_on();
            let kids = base
                .children
                .iter()
                .filter(|c| !focus || is_tenant(c) || c.needs || c.needs_below > 0);
            // The cards draw the level as the breadcrumb, not as a card.
            let cards = app.toggles.view == View::Cards;
            (!cards)
                .then_some(head)
                .into_iter()
                .chain(kids.map(|c| {
                    let mut r = row(1, c, false, m);
                    r.summary = is_tenant(c);
                    r
                }))
                .collect()
        }
        Levels::Tenants if app.toggles.view == View::Table => {
            // Only the picked item's tree: a tenant's sous and all under it, or the chef with
            // its own commis and jobs (its tenants are the strip's other items).
            let base = block_tree(app, strip_base(app, &tree));
            let mut out = vec![];
            walk_tree(&base, 0, None, true, (app, m), &mut out);
            out
        }
        Levels::All | Levels::Tenants => {
            let table = app.toggles.view == View::Table;
            let tree = if table { block_tree(app, tree) } else { tree };
            let mut out = vec![];
            walk_tree(&tree, 0, None, true, (app, m), &mut out);
            if table {
                mark_gaps(&mut out);
            }
            out
        }
    }
}

/// Focus keeps what needs the author, its ancestors and every tenant; a tenant with nothing
/// for the author is folded to its summary (not the `top` row). A tenant row carries its
/// summary when folded, and always in focus (its calm cooks are hidden).
fn walk_tree(
    n: &Node,
    depth: usize,
    rail: Option<&str>,
    top: bool,
    (app, m): (&App, &Model),
    out: &mut Vec<VisRow>,
) {
    let focus = app.focus_on();
    let tenant = is_tenant(n);
    let calm_in_focus = focus && tenant && n.needs_below == 0 && !top;
    let open = !app.folded(&n.key) && !calm_in_focus;
    let mut r = row(depth, n, open, m);
    r.summary = tenant && (!r.open || focus);
    // The rail of the tenant's block: its own row and all under it.
    let rail = if tenant { n.tenant.as_deref() } else { rail };
    r.rail = rail.map(String::from);
    // The cooks of an open at-rest row stand level with it.
    let below = if n.role == NodeRole::Rest {
        depth
    } else {
        depth + 1
    };
    out.push(r);
    if open {
        for c in n
            .children
            .iter()
            .filter(|c| !focus || is_tenant(c) || c.needs || c.needs_below > 0)
        {
            walk_tree(c, below, rail, false, (app, m), out);
        }
    }
}

/// The strip's picked item as a tree: the picked tenant's node, else the root without its
/// tenants (an unknown or hidden pick falls back to it).
fn strip_base(app: &App, tree: &Node) -> Node {
    let picked = app
        .toggles
        .strip_pick
        .as_deref()
        .and_then(|t| strip_tenant(tree, t));
    match picked {
        Some(n) => n.clone(),
        None => Node {
            children: tree
                .children
                .iter()
                .filter(|c| !is_tenant(c))
                .cloned()
                .collect(),
            ..tree.clone()
        },
    }
}

/// A strip item's node (the chef's: the root without its tenants), as the dot reads it.
pub fn strip_node(app: &App, m: &Model, item: Option<&str>) -> Option<Node> {
    let tree = grouped_tree(app, m);
    match item {
        Some(t) => strip_tenant(&tree, t).cloned(),
        None => Some(Node {
            children: tree
                .children
                .iter()
                .filter(|c| !is_tenant(c))
                .cloned()
                .collect(),
            ..tree
        }),
    }
}

fn strip_tenant<'a>(tree: &'a Node, tenant: &str) -> Option<&'a Node> {
    tree.children
        .iter()
        .find(|c| is_tenant(c) && c.tenant.as_deref() == Some(tenant))
}

/// The strip's items in order: the chef (`None`), then the shown tenants.
pub fn strip_items(app: &App, m: &Model) -> Vec<Option<String>> {
    let tree = grouped_tree(app, m);
    std::iter::once(None)
        .chain(
            tree.children
                .iter()
                .filter(|c| is_tenant(c))
                .map(|c| c.tenant.clone()),
        )
        .collect()
}

fn next_autonomy(a: Autonomy) -> Autonomy {
    match a {
        Autonomy::Command => Autonomy::Plan,
        Autonomy::Plan => Autonomy::Auto,
        Autonomy::Auto => Autonomy::Command,
    }
}

impl App {
    pub fn new(toggles: Toggles) -> Self {
        Self {
            toggles,
            ..Default::default()
        }
    }

    /// Turns a tenant group off or on in the brigade.
    pub fn toggle_group(&mut self, m: &Model, name: &str) {
        let h = &mut self.toggles.hidden_groups;
        match h.iter().position(|g| g == name) {
            Some(i) => {
                h.remove(i);
            }
            None => h.push(name.into()),
        }
        self.after_groups(m);
    }

    /// Whether a row's children are folded away in the tree.
    fn folded(&self, key: &NodeKey) -> bool {
        match key {
            NodeKey::Rest(_) => !self.rest_open.contains(key),
            _ => self.collapsed.contains(key),
        }
    }

    fn set_folded(&mut self, key: NodeKey, fold: bool) {
        let (set, add) = match key {
            NodeKey::Rest(_) => (&mut self.rest_open, !fold),
            _ => (&mut self.collapsed, fold),
        };
        if add {
            set.insert(key);
        } else {
            set.remove(&key);
        }
    }

    /// `key` is the head row of the one-level view: the drilled node, or the root on top.
    pub fn is_head(&self, key: &NodeKey) -> bool {
        self.toggles.levels == Levels::One && self.drill.last().unwrap_or(&NodeKey::Root) == key
    }

    /// Opens the settings dialog on the current toggles: every configured tenant (hidden
    /// groups too) in the brigade's order.
    pub fn open_settings(&mut self, m: &Model) {
        let mut tenants: Vec<Node> = m
            .tree
            .children
            .iter()
            .filter(|c| is_tenant(c))
            .cloned()
            .collect();
        order_tenants(&mut tenants, &self.toggles.tenant_order);
        let order = tenants.into_iter().filter_map(|n| n.tenant).collect();
        self.settings = Some(Settings {
            style: self.toggles.tenant_style,
            cols: self.toggles.cols,
            order,
            at: SetAt::Style,
        });
    }

    /// ⏎ in the settings: applies them (the board saves the toggles) and closes.
    fn save_settings(&mut self, m: &Model) {
        if let Some(s) = self.settings.take() {
            self.toggles.tenant_style = s.style;
            self.toggles.cols = s.cols;
            self.toggles.tenant_order = s.order;
            self.after_groups(m);
        }
    }

    /// Switches the level mode; the strip picks the tenant the selection is in.
    pub fn set_levels(&mut self, m: &Model, l: Levels) {
        self.toggles.levels = l;
        self.drill.clear();
        if l == Levels::Tenants
            && let Some(key) = self.sel_brigade.clone()
        {
            let tree = grouped_tree(self, m);
            let home = tree.children.iter().find(|c| {
                let rest = c.tenant.clone().map(NodeKey::Rest);
                is_tenant(c) && (find(c, &key).is_some() || rest.as_ref() == Some(&key))
            });
            if home.is_some() || find(&tree, &key).is_some() {
                self.toggles.strip_pick = home.and_then(|c| c.tenant.clone());
            }
        }
        self.sync(m);
    }

    /// Picks a strip item (`None`: the chef) and selects its top row.
    pub fn pick_strip(&mut self, m: &Model, tenant: Option<String>) {
        self.toggles.strip_pick = tenant;
        let top = visible(self, m).first().map(|r| r.node.key.clone());
        if top != self.sel_brigade {
            self.reset_thread_view();
        }
        self.sel_brigade = top;
        self.sync(m);
    }

    /// Focus filters the table only; the cards show every row.
    pub fn focus_on(&self) -> bool {
        self.toggles.focus && self.toggles.view == View::Table
    }

    /// Focus on or off (`F`, the `all | needs you` segments); the selection stays valid.
    pub fn set_focus(&mut self, m: &Model, on: bool) {
        self.toggles.focus = on;
        self.after_groups(m);
    }

    /// `g0`: every group on.
    pub fn show_all_groups(&mut self, m: &Model) {
        self.toggles.hidden_groups.clear();
        self.after_groups(m);
    }

    /// Keeps the drill and the selection valid once groups changed: a drill into a hidden
    /// tenant goes to the top (one the text filter alone hides stays); a hidden selection
    /// moves to the chef (all levels) or the first shown row (one level).
    fn after_groups(&mut self, m: &Model) {
        // Only the open node counts (`visible` reads `drill.last()`); a parent id may be stale
        // after its sous restarted.
        let tree = grouped_tree(self, m);
        if self.drill.last().is_some_and(|k| find(&tree, k).is_none()) {
            self.drill.clear();
        }
        let rows = visible(self, m);
        if let Some(i) = rows
            .iter()
            .position(|r| Some(&r.node.key) == self.sel_brigade.as_ref())
        {
            self.last_brigade_idx = i;
            return;
        }
        // All levels: the first row is the chef.
        self.sel_brigade = rows.first().map(|r| r.node.key.clone());
        self.last_brigade_idx = 0;
        self.reset_thread_view();
    }

    /// Open a text box, with the draft kept for its addressee if there is one.
    pub fn open(&mut self, mut input: Input) {
        if let Some(k) = input.draft_key()
            && let Some(d) = self.drafts.remove(&k)
            && let Some(e) = input.editor_mut()
        {
            *e = d;
        }
        self.input = input;
    }

    /// Close the open box, keeping its text as the addressee's draft; an empty box drops it.
    pub fn park(&mut self) {
        let mut input = std::mem::take(&mut self.input);
        let Some(k) = input.draft_key() else { return };
        match input.editor_mut().map(std::mem::take) {
            Some(e) if !e.text().trim().is_empty() => {
                self.drafts.insert(k, e);
            }
            _ => {
                self.drafts.remove(&k);
            }
        }
    }

    /// A sent text whose act failed goes back to its addressee's draft, unless a newer draft
    /// or an open box for it is there. True when it was kept.
    pub fn keep_unsent(&mut self, act: &Act) -> bool {
        let (k, e) = match act {
            Act::Answer {
                qid,
                reply: Reply::Text(t),
            } => (DraftKey::Answer(*qid), Editor::with_text(true, t)),
            Act::Message { agent, text } => {
                (DraftKey::Message(*agent), Editor::with_text(true, text))
            }
            Act::Chef(text) => (DraftKey::Chef, Editor::with_text(true, text)),
            Act::Assign { tenant, task, note } => {
                let t = match note {
                    Some(n) => format!("{task} {n}"),
                    None => task.clone(),
                };
                (
                    DraftKey::Assign(tenant.clone()),
                    Editor::with_text(false, &t),
                )
            }
            Act::PlanReturn { qid, comment } => {
                (DraftKey::Comment(*qid), Editor::with_text(true, comment))
            }
            Act::NoticeAnswer {
                id, text: Some(t), ..
            } => (DraftKey::Notice(*id), Editor::with_text(true, t)),
            Act::Triage {
                tenant,
                job,
                check,
                ok,
                why,
            } => (
                DraftKey::Triage(format!("{tenant}/{job}/{check}"), *ok),
                Editor::with_text(true, why),
            ),
            _ => return false,
        };
        if self.input.draft_key().as_ref() == Some(&k) {
            // The box is open for it (a stash came back into it): the failed text is stashed.
            if self.stashes.contains_key(&k) {
                return false;
            }
            self.stashes.insert(k, e);
            return true;
        }
        if self.drafts.contains_key(&k) {
            return false;
        }
        self.drafts.insert(k, e);
        true
    }

    /// The draft kept for `k` (not the open box's text).
    pub fn draft(&self, k: &DraftKey) -> Option<&Editor> {
        self.drafts.get(k)
    }

    /// The text stashed with Ctrl+S for `k`.
    pub fn stash(&self, k: &DraftKey) -> Option<&Editor> {
        self.stashes.get(k)
    }

    /// A clipboard image saved for `k`'s box (`Act::SaveImage`): `[image: <path>] ` goes in at
    /// the open box's cursor, else at the end of its draft (a new draft if there is none).
    pub fn put_image(&mut self, k: &DraftKey, path: &str) {
        let r = format!("[image: {path}] ");
        let gap = |t: &str| {
            if t.is_empty() || t.ends_with(char::is_whitespace) {
                ""
            } else {
                " "
            }
        };
        if self.input.draft_key().as_ref() == Some(k)
            && let Some(e) = self.input.editor_mut()
        {
            let t = e.text();
            e.paste(&format!("{}{r}", gap(&t)));
            return;
        }
        let multiline = k.multiline();
        // The draft's editor itself, so its paste tokens stay.
        let d = self
            .drafts
            .entry(k.clone())
            .or_insert_with(|| Editor::new(multiline));
        let g = gap(&d.text());
        d.push_end(&format!("{g}{r}"));
    }

    /// Every kept text for `<state>/drafts.json`: drafts, stashes, and the open box's text
    /// (a reload closes the board with the box open) as its draft.
    pub fn drafts_snapshot(&self) -> super::drafts::Drafts {
        let kept = |key: &DraftKey, e: &Editor, stash: bool| super::drafts::Kept {
            key: key.clone(),
            stash,
            multiline: e.multiline(),
            text: e.text(),
        };
        let mut v: Vec<_> = self.drafts.iter().map(|(k, e)| kept(k, e, false)).collect();
        v.extend(self.stashes.iter().map(|(k, e)| kept(k, e, true)));
        if let (Some(k), Some(e)) = (self.input.draft_key(), self.input.editor())
            && !e.text().trim().is_empty()
        {
            v.retain(|x| x.stash || x.key != k);
            v.push(kept(&k, e, false));
        }
        v.sort();
        super::drafts::Drafts { kept: v }
    }

    /// A restarted board takes back the drafts and stashes `drafts_snapshot` wrote.
    pub fn restore_drafts(&mut self, d: super::drafts::Drafts) {
        for k in d.kept {
            let e = Editor::with_text(k.key.multiline(), &k.text);
            if k.stash {
                self.stashes.insert(k.key, e);
            } else {
                self.drafts.insert(k.key, e);
            }
        }
    }

    /// The open box's stash.
    pub fn open_stash(&self) -> Option<&Editor> {
        self.stashes.get(&self.input.draft_key()?)
    }

    /// Ctrl+S in the open box: its text is put aside; an empty box takes the stash back; a
    /// box with text and a stash swaps them.
    pub fn stash_flip(&mut self) {
        let Some(k) = self.input.draft_key() else {
            return;
        };
        let Some(e) = self.input.editor_mut() else {
            return;
        };
        let multiline = e.multiline();
        let had = !e.text().trim().is_empty();
        let back = self.stashes.remove(&k);
        let back_some = back.is_some();
        let mine = std::mem::replace(e, back.unwrap_or_else(|| Editor::new(multiline)));
        if had {
            self.stashes.insert(k, mine);
        }
        self.status = match (had, back_some) {
            (true, false) => "stashed · ctrl+s or the next send brings it back".into(),
            (true, true) => "swapped with the stash".into(),
            (false, true) => "the stash is back".into(),
            (false, false) => "nothing to stash".into(),
        };
    }

    /// After a send from a box: its stash comes back, into the same box when its addressee
    /// stays (a message, the chef), else as the addressee's draft.
    fn unstash_after_send(&mut self, sent: &Input) {
        let Some(k) = sent.draft_key() else { return };
        let Some(e) = self.stashes.remove(&k) else {
            return;
        };
        match sent {
            Input::Message { agent, .. } => {
                self.input = Input::Message {
                    agent: *agent,
                    text: e,
                }
            }
            Input::Chef(_) => self.input = Input::Chef(e),
            _ => {
                self.drafts.insert(k, e);
            }
        }
    }

    /// Whether the board captures the mouse: always but in select mode (`y`), which leaves it to
    /// the terminal (Herdr) to select and copy text. A text box keeps it, so that a click
    /// elsewhere leaves the box; when it let the mouse go, clicks seemed dead.
    pub fn wants_mouse(&self) -> bool {
        !self.select
    }

    /// A click elsewhere leaves the open text: a box's is kept as its draft (as Esc does), the
    /// filter goes on filtering (as ⏎ does).
    fn blur(&mut self) {
        if matches!(self.input, Input::Filter(_)) {
            self.input = Input::None;
        } else {
            self.park();
        }
    }

    /// Whether a letter goes into a text (a box, the filter) rather than being a hotkey.
    pub fn takes_text(&self) -> bool {
        matches!(self.input, Input::Filter(_)) || self.input.editor().is_some()
    }

    /// Keep selections valid after a refresh: stay on the same id; if it is gone, take the
    /// row now at the last selected position.
    pub fn sync(&mut self, m: &Model) {
        for t in m
            .tree
            .children
            .iter()
            .filter(|t| t.role == NodeRole::Tenant)
        {
            if self.folded_once.insert(t.key.clone()) {
                self.collapsed.insert(t.key.clone());
            }
        }
        let rows = visible(self, m);
        match rows
            .iter()
            .position(|r| Some(&r.node.key) == self.sel_brigade.as_ref())
        {
            Some(i) => self.last_brigade_idx = i,
            None => {
                let i = self.last_brigade_idx.min(rows.len().saturating_sub(1));
                self.sel_brigade = rows.get(i).map(|r| r.node.key.clone());
                self.reset_thread_view();
            }
        }
        let items = m.pass_items();
        let at = self.pass_at();
        match items.iter().position(|i| Some(*i) == at) {
            Some(i) => {
                self.last_pass_idx = i;
                self.pick_pass(at);
            }
            None => {
                let i = self.last_pass_idx.min(items.len().saturating_sub(1));
                self.pick_pass(items.get(i).copied());
            }
        }
        let orders = super::orders::shown(self, m);
        let at = orders
            .iter()
            .position(|r| Some(r.order.id) == self.sel_order)
            .unwrap_or_else(|| self.last_order_idx.min(orders.len().saturating_sub(1)));
        self.last_order_idx = at;
        let left = |id: i64| m.orders.iter().all(|r| r.order.id != id);
        if self.sel_order.is_some_and(left) {
            self.order_moved = Some(std::time::Instant::now());
        }
        self.sel_order = orders.get(at).map(|r| r.order.id);
        self.sel_history = self.sel_history.min(m.history.len().saturating_sub(1));
        if self
            .sel_insp_tenant
            .as_ref()
            .is_none_or(|t| !m.insp_tenants.contains(t))
        {
            self.sel_insp_tenant = m.insp_tenants.first().cloned();
            self.sel_insp_row = 0;
        }
        // The selection finds its row again by key (rows above it may have gone).
        match self.sel_insp_key.clone() {
            Some(k) => self.insp_select(m, &k),
            None => {
                let rows = self.insp_rows(m);
                self.insp_pick(&rows, self.sel_insp_row);
            }
        }
    }

    /// The inspector rows: the selected tenant's, or every tenant's in the tree.
    pub fn insp_rows(&self, m: &Model) -> Vec<super::inspector::InspRow> {
        let open_job = |t: &str, job: &str| {
            self.insp_open
                .get(&(t.to_string(), job.to_string()))
                .copied()
        };
        if self.toggles.insp_tree {
            return super::inspector::tree(
                m,
                |t| self.insp_open_tenant.get(t).copied(),
                open_job,
                self.toggles.insp_problems,
            );
        }
        let Some(t) = self.sel_insp_tenant.as_deref() else {
            return Vec::new();
        };
        super::inspector::shown(
            super::inspector::rows(m, t),
            |job| open_job(t, job),
            self.toggles.insp_problems,
        )
    }

    /// Select row `i` of `rows` (clamped) and remember its key.
    pub fn insp_pick(&mut self, rows: &[super::inspector::InspRow], i: usize) {
        self.sel_insp_row = i.min(rows.len().saturating_sub(1));
        self.sel_insp_key =
            (!rows.is_empty()).then(|| super::inspector::key_of(rows, self.sel_insp_row));
    }

    /// Select the row of `k` if it is shown, else its job's, else its tenant's, else the first.
    fn insp_select(&mut self, m: &Model, k: &super::inspector::RowKey) {
        use super::inspector::{RowKey, key_of};
        let rows = self.insp_rows(m);
        let find = |k: &RowKey| (0..rows.len()).find(|&i| &key_of(&rows, i) == k);
        let at = match k {
            RowKey::Check(t, j, _) => find(k)
                .or_else(|| find(&RowKey::Job(t.clone(), j.clone())))
                .or_else(|| find(&RowKey::Tenant(t.clone()))),
            RowKey::Job(t, _) => find(k).or_else(|| find(&RowKey::Tenant(t.clone()))),
            RowKey::Tenant(_) => find(k),
        };
        self.insp_pick(&rows, at.unwrap_or(0));
    }

    /// The selected row's key, from the selected index (tests and the view set the index).
    fn insp_key(&self, m: &Model) -> Option<super::inspector::RowKey> {
        let rows = self.insp_rows(m);
        (self.sel_insp_row < rows.len()).then(|| super::inspector::key_of(&rows, self.sel_insp_row))
    }

    /// Space: fold or open the selected tenant or job; on a check, fold its job and select it.
    pub fn insp_fold(&mut self, m: &Model) {
        let rows = self.insp_rows(m);
        let Some(r) = rows.get(self.sel_insp_row) else {
            return;
        };
        let open = match (
            &r.head,
            r.fold,
            super::inspector::is_child(&rows, self.sel_insp_row),
        ) {
            (Some(h), _, _) => !h.open,
            (None, Some(f), _) => !f.open,
            (None, None, true) => false,
            (None, None, false) => return,
        };
        self.insp_set_fold(m, open);
    }

    /// `→` / `←` in the tree: open or fold the selected tenant or job (a check: its job).
    fn insp_set_fold(&mut self, m: &Model, open: bool) {
        use super::inspector::RowKey;
        let Some(k) = self.insp_key(m) else { return };
        let k = match k {
            RowKey::Tenant(t) => {
                self.insp_open_tenant.insert(t.clone(), open);
                RowKey::Tenant(t)
            }
            RowKey::Job(t, j) | RowKey::Check(t, j, _) => {
                self.insp_open.insert((t.clone(), j.clone()), open);
                RowKey::Job(t, j)
            }
        };
        self.insp_select(m, &k);
    }

    /// `f`: all rows, or only the ones that need a look; the selection stays on its row when
    /// it is still shown, else its job's, its tenant's, the first.
    pub fn insp_flip_view(&mut self, m: &Model) {
        let k = self.insp_key(m);
        self.toggles.insp_problems = !self.toggles.insp_problems;
        match k {
            Some(k) => self.insp_select(m, &k),
            None => {
                let rows = self.insp_rows(m);
                self.insp_pick(&rows, 0);
            }
        }
    }

    /// `t`: the tree of all tenants, or one tenant beside the sidebar; the selected row stays
    /// selected (into the tree its tenant and job open; back from a tenant row, that tenant's
    /// first row).
    pub fn insp_flip_mode(&mut self, m: &Model) {
        use super::inspector::RowKey;
        let k = self.insp_key(m);
        self.toggles.insp_tree = !self.toggles.insp_tree;
        let tenant = match &k {
            Some(RowKey::Tenant(t) | RowKey::Job(t, _) | RowKey::Check(t, _, _)) => Some(t.clone()),
            None => None,
        };
        if self.toggles.insp_tree {
            if let Some(t) = &tenant {
                self.insp_open_tenant.insert(t.clone(), true);
            }
            if let Some(RowKey::Check(t, j, _) | RowKey::Job(t, j)) = &k {
                self.insp_open.insert((t.clone(), j.clone()), true);
            }
        } else if let Some(t) = tenant {
            self.sel_insp_tenant = Some(t);
        }
        match k {
            Some(RowKey::Tenant(_)) | None => {
                let rows = self.insp_rows(m);
                self.insp_pick(&rows, 0);
            }
            Some(k) => self.insp_select(m, &k),
        }
    }

    /// The selected inspector row, if any.
    pub fn insp_row(&self, m: &Model) -> Option<super::inspector::InspRow> {
        self.insp_rows(m).into_iter().nth(self.sel_insp_row)
    }

    /// `s`: hand the selected check (a row under its job), or the job's failing checks, to the
    /// tenant's sous.
    pub fn insp_hand_row(&mut self, m: &Model) -> Option<Act> {
        let rows = self.insp_rows(m);
        let r = rows.get(self.sel_insp_row)?;
        if !r.handable {
            self.status =
                "nothing to hand to the sous here: no failing check that is not acked or with it"
                    .into();
            return None;
        }
        Some(Act::HandToSous {
            target: match (
                &r.check,
                super::inspector::is_child(&rows, self.sel_insp_row),
            ) {
                (Some(c), true) => format!("{}/{}/{c}", r.tenant, r.job),
                _ => format!("{}/{}", r.tenant, r.job),
            },
        })
    }

    /// `p`: pause or resume the selected check (a row under its job) or job.
    pub fn insp_pause_row(&self, m: &Model) -> Option<Act> {
        use super::inspector::{HeldBy, is_child};
        let rows = self.insp_rows(m);
        let r = rows.get(self.sel_insp_row)?;
        Some(match (&r.check, is_child(&rows, self.sel_insp_row)) {
            (Some(c), true) => Act::Pause {
                target: format!("{}/{}/{c}", r.tenant, r.job),
                pause: r.held != Some(HeldBy::Check),
            },
            _ => Act::Pause {
                target: format!("{}/{}", r.tenant, r.job),
                pause: !r.paused,
            },
        })
    }

    /// `P`: pause or resume the selected tenant (in the tree: only on its row).
    pub fn insp_pause_tenant(&mut self, m: &Model) -> Option<Act> {
        let t = if self.toggles.insp_tree {
            match self.insp_row(m).filter(|r| r.head.is_some()) {
                Some(r) => r.tenant,
                None => {
                    self.status = "select a tenant row to pause it".into();
                    return None;
                }
            }
        } else {
            self.sel_insp_tenant.clone()?
        };
        let pause = m.insp.holds.tenant(&t).is_none();
        Some(Act::Pause { target: t, pause })
    }

    /// The pause-all button.
    pub fn insp_pause_all(&self, m: &Model) -> Act {
        Act::Pause {
            target: "*".into(),
            pause: m.insp.holds.all().is_none(),
        }
    }

    /// The right panel's tab for `n`: the picked one if it is there, else the first.
    pub fn side_view(&self, m: &Model, n: &Node) -> Option<SideTab> {
        let tabs = side_tabs(m, n);
        self.side
            .filter(|t| tabs.contains(t))
            .or(tabs.first().copied())
    }

    /// Another agent is selected: its thread starts at the newest line, its panel on its
    /// default tab.
    fn reset_thread_view(&mut self) {
        self.thread_scroll = 0;
        self.thread_max.set(None);
        self.tool_runs.clear();
        self.tool_outs.clear();
        self.side = None;
        self.sub_scroll = 0;
    }

    /// The brigade's view keeps the selected row on screen (not after the wheel moved it away).
    pub fn brigade_follows(&self) -> bool {
        self.brigade_free.is_none() || self.brigade_free != self.sel_brigade
    }

    /// The wheel over the brigade scrolls its rows; the selection (and its thread) stays.
    fn scroll_brigade(&mut self, down: bool) {
        if self.toggles.thread == ThreadSize::Full {
            return;
        }
        let by = match self.toggles.view {
            View::Table => THREAD_WHEEL,
            View::Cards => 1,
        };
        let top = self.brigade_top.get();
        self.brigade_top.set(if down {
            (top + by).min(self.brigade_max.get())
        } else {
            top.saturating_sub(by)
        });
        self.brigade_free = self.sel_brigade.clone();
    }

    fn move_brigade(&mut self, m: &Model, delta: isize) {
        let rows = visible(self, m);
        if rows.is_empty() {
            return;
        }
        let cur = rows
            .iter()
            .position(|r| Some(&r.node.key) == self.sel_brigade.as_ref())
            .unwrap_or(0);
        let i = (cur as isize + delta).clamp(0, rows.len() as isize - 1) as usize;
        self.sel_brigade = Some(rows[i].node.key.clone());
        self.last_brigade_idx = i;
    }

    fn move_pass(&mut self, m: &Model, delta: isize, wrap: bool) {
        let items = m.pass_items();
        if items.is_empty() {
            return;
        }
        let n = items.len() as isize;
        let at = self.pass_at();
        let cur = items.iter().position(|i| Some(*i) == at).unwrap_or(0) as isize;
        let i = if wrap {
            (cur + delta).rem_euclid(n)
        } else {
            (cur + delta).clamp(0, n - 1)
        } as usize;
        self.pick_pass(Some(items[i]));
        self.last_pass_idx = i;
    }

    pub fn selected_node(&self, m: &Model) -> Option<Node> {
        let key = self.sel_brigade.as_ref()?;
        visible(self, m)
            .into_iter()
            .find(|r| &r.node.key == key)
            .map(|r| r.node)
    }

    /// A multi question's options checked on the board, in order.
    pub fn multi_checked(&self, qid: i64) -> Vec<u8> {
        self.multi_on
            .get(&qid)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    fn checked_items(&self, m: &Model, qid: i64) -> Vec<u32> {
        let unchecked = self.plan_unchecked.get(&qid);
        m.plan_items
            .get(&qid)
            .map(|items| {
                items
                    .iter()
                    .map(|i| i.idx)
                    .filter(|i| unchecked.is_none_or(|u| !u.contains(i)))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Board shortcuts follow key positions on a standard Russian keyboard. Terminals
/// may report a shifted letter in uppercase, with a Shift flag, or both.
fn command_key(mut k: KeyEvent) -> KeyEvent {
    if !k.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
        return k;
    }
    let KeyCode::Char(c) = k.code else { return k };
    let (layout, upper) = match c {
        'а'..='я' | 'ё' => ("ёйцукенгшщзхъфывапролджэячсмитьбю", false),
        'А'..='Я' | 'Ё' => ("ЁЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮ", true),
        _ => return k,
    };
    let us = if upper || k.modifiers.contains(KeyModifiers::SHIFT) {
        b"~QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>"
    } else {
        b"`qwertyuiop[]asdfghjkl;'zxcvbnm,."
    };
    if let Some(i) = layout.chars().position(|key| key == c) {
        k.code = KeyCode::Char(char::from(us[i]));
    }
    k
}

/// Handle one key. Returns the action to run, if any.
pub fn on_key(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
        return Some(Act::Quit);
    }
    app.brigade_free = None;
    if app.input != Input::None {
        return on_input(app, k);
    }
    let k = command_key(k);
    if app.help {
        app.help = false;
        return None;
    }
    if app.settings.is_some() {
        on_settings(app, m, k);
        return None;
    }
    app.status.clear();
    // Select mode: the terminal has the mouse; `y` or Esc takes it back, other keys work.
    if k.modifiers.is_empty()
        && (k.code == KeyCode::Char('y') || (app.select && k.code == KeyCode::Esc))
    {
        app.select = !app.select;
        return None;
    }
    if k.code == KeyCode::Char(',') && k.modifiers.is_empty() {
        app.open_settings(m);
        return None;
    }
    // `g` then a digit: a tenant group (before the digits that switch tabs).
    let bare = k.modifiers.difference(KeyModifiers::SHIFT).is_empty();
    if std::mem::take(&mut app.pending_g) && app.toggles.tab == Tab::Brigade && bare {
        match k.code {
            KeyCode::Char('0') => {
                app.show_all_groups(m);
                return None;
            }
            KeyCode::Char(c @ '1'..='9') => {
                if let Some(g) = m.groups.get(c as usize - '1' as usize) {
                    app.toggle_group(m, &g.name.clone());
                }
                return None;
            }
            _ => {}
        }
    }
    if k.code == KeyCode::Char('g') && k.modifiers.is_empty() && app.toggles.tab == Tab::Brigade {
        app.pending_g = true;
        app.status = "group: 1-9 show / hide · 0 all on".into();
        return None;
    }
    match k.code {
        KeyCode::F(1) => {
            app.help = true;
            return None;
        }
        KeyCode::F(5) => {
            app.input = Input::Confirm(Pending::Reload);
            return None;
        }
        KeyCode::F(12) => {
            app.mouse_debug = !app.mouse_debug;
            app.status = if app.mouse_debug {
                "mouse debug on: click anywhere"
            } else {
                "mouse debug off"
            }
            .into();
            return None;
        }
        KeyCode::Char('q') => return Some(Act::Quit),
        KeyCode::Tab | KeyCode::BackTab => {
            let n = TABS.len();
            let i = TABS.iter().position(|t| *t == app.toggles.tab).unwrap_or(0);
            let d = if k.code == KeyCode::Tab { 1 } else { n - 1 };
            app.toggles.tab = TABS[(i + d) % n];
            return None;
        }
        KeyCode::Char(c @ '1'..='5') if app.toggles.tab != Tab::Pass => {
            app.toggles.tab = TABS[c as usize - '1' as usize];
            return None;
        }
        KeyCode::Char('/') => {
            app.input = Input::Filter(app.filter.clone());
            return None;
        }
        KeyCode::Esc => {
            // Esc undoes the nearest thing: the filter first, then one drill level.
            if !app.filter.is_empty() {
                app.filter.clear();
                app.sync(m);
            } else if app.toggles.tab == Tab::Brigade && app.toggles.thread == ThreadSize::Full {
                app.toggles.thread = ThreadSize::Half;
            } else if app.toggles.tab == Tab::Brigade {
                go_up(app, m);
            }
            return None;
        }
        _ => {}
    }
    match app.toggles.tab {
        Tab::Brigade => {
            let before = app.sel_brigade.clone();
            let act = on_brigade(app, m, k);
            if app.sel_brigade != before {
                app.reset_thread_view();
            }
            act
        }
        Tab::Pass => on_pass(app, m, k),
        Tab::Orders => super::orders::on_key(app, m, k),
        Tab::History => {
            match k.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    app.sel_history = app.sel_history.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.sel_history = (app.sel_history + 1).min(m.history.len().saturating_sub(1))
                }
                _ => {}
            }
            None
        }
        Tab::Inspector => on_inspector(app, m, k),
    }
}

/// Inspector keys: ↑↓ rows, ←→ tenants, space fold a job, f all / problems, r run now (a check:
/// its job), s → sous, p pause
/// / resume the job or check, P the tenant, a ack, ⏎ open the run.
fn on_inspector(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    let rows = app.insp_rows(m);
    let n = rows.len();
    // A tenant's row in the tree: the keys of a job or check do nothing there.
    let on_head = rows.get(app.sel_insp_row).is_some_and(|r| r.head.is_some());
    if on_head
        && matches!(
            k.code,
            KeyCode::Char('r' | 's' | 'p' | 'a' | 'o' | 'x') | KeyCode::Enter
        )
    {
        app.status = "select a job or check".into();
        return None;
    }
    match k.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.insp_pick(&rows, app.sel_insp_row.saturating_sub(1))
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.insp_pick(&rows, (app.sel_insp_row + 1).min(n.saturating_sub(1)))
        }
        KeyCode::Right | KeyCode::Char('l') if app.toggles.insp_tree => app.insp_set_fold(m, true),
        KeyCode::Left | KeyCode::Char('h') if app.toggles.insp_tree => app.insp_set_fold(m, false),
        KeyCode::Char('t') => app.insp_flip_mode(m),
        KeyCode::Left | KeyCode::Right | KeyCode::Char('h') | KeyCode::Char('l') => {
            let ts = &m.insp_tenants;
            if ts.is_empty() {
                return None;
            }
            let i = ts
                .iter()
                .position(|t| Some(t) == app.sel_insp_tenant.as_ref())
                .unwrap_or(0);
            let back = matches!(k.code, KeyCode::Left | KeyCode::Char('h'));
            let j = if back {
                i.saturating_sub(1)
            } else {
                (i + 1).min(ts.len() - 1)
            };
            if j != i {
                app.sel_insp_tenant = Some(ts[j].clone());
                let rows = app.insp_rows(m);
                app.insp_pick(&rows, 0);
            }
        }
        KeyCode::Char('r') => {
            let r = app.insp_row(m)?;
            return Some(Act::RunJob {
                tenant: r.tenant,
                job: r.job,
            });
        }
        KeyCode::Char(c @ ('o' | 'x')) => {
            let r = app.insp_row(m)?;
            let (Some(check), true) = (r.check, r.triage.as_ref().is_some_and(|t| t.waiting()))
            else {
                app.status = "no WARN waiting for triage here".into();
                return None;
            };
            app.open(Input::Triage {
                tenant: r.tenant,
                job: r.job,
                check,
                ok: c == 'o',
                text: Editor::new(true),
            });
        }
        KeyCode::Char('s') => return app.insp_hand_row(m),
        KeyCode::Char(' ') => app.insp_fold(m),
        KeyCode::Char('f') => app.insp_flip_view(m),
        KeyCode::Char('p') => return app.insp_pause_row(m),
        KeyCode::Char('P') => return app.insp_pause_tenant(m),
        KeyCode::Char('a') => {
            let r = app.insp_row(m)?;
            let Some(check) = r.check else {
                app.status = "select a check to ack".into();
                return None;
            };
            return Some(Act::AckCheck {
                tenant: r.tenant,
                job: r.job,
                check,
            });
        }
        KeyCode::Enter => {
            let r = app.insp_row(m)?;
            let Some(path) = r.run_path else {
                app.status = "no run yet".into();
                return None;
            };
            return Some(Act::OpenRun {
                tenant: r.tenant,
                path,
            });
        }
        _ => {}
    }
    None
}

/// Handle one mouse event against the clickable areas of the last frame. Clicks reuse the
/// key handlers, so a click can do nothing a key could not.
pub fn on_mouse(
    app: &mut App,
    m: &Model,
    hits: &Hits,
    ev: MouseEvent,
    now: std::time::Instant,
) -> Option<Act> {
    let act = mouse(app, m, hits, ev, now);
    if app.mouse_debug && ev.kind != MouseEventKind::Moved {
        let what = hits
            .at(ev.column, ev.row)
            .map_or("nothing".to_string(), |t| format!("{t:?}"));
        app.status = format!("mouse {:?} at {},{} → {what}", ev.kind, ev.column, ev.row);
    }
    act
}

fn mouse(
    app: &mut App,
    m: &Model,
    hits: &Hits,
    ev: MouseEvent,
    now: std::time::Instant,
) -> Option<Act> {
    if matches!(ev.kind, MouseEventKind::Moved | MouseEventKind::Drag(_)) {
        app.hover = Some((ev.column, ev.row));
        return None;
    }
    if app.takes_text() {
        // A click outside the open box leaves it and then does what it does anywhere; the
        // wheel scrolls what is under it and leaves the box open.
        if ev.kind == MouseEventKind::Down(MouseButton::Left) {
            if hits.at(ev.column, ev.row) == Some(&Target::OpenBox) {
                return None;
            }
            app.blur();
        }
    } else if app.input != Input::None {
        return None;
    }
    app.pending_g = false;
    if let Some(s) = app.settings.as_mut() {
        // The dialog takes the clicks; the board under it takes none.
        if ev.kind != MouseEventKind::Down(MouseButton::Left) {
            return None;
        }
        match hits.at(ev.column, ev.row) {
            Some(Target::SetStyle(st)) => s.style = *st,
            Some(Target::SetCol(c)) => {
                s.cols.flip(*c);
                s.at = SetAt::Col(*c);
            }
            Some(Target::SetRow(i)) => s.at = SetAt::Order(*i),
            Some(Target::SetMove(i, up)) => s.shift(*i, *up),
            Some(Target::SetSave) => app.save_settings(m),
            Some(Target::SetCancel) => app.settings = None,
            _ => {}
        }
        return None;
    }
    let plain = |c: KeyCode| KeyEvent::new(c, KeyModifiers::NONE);
    match ev.kind {
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if !app.help => {
            // Over the subtask list the wheel scrolls the list, up to its end.
            if matches!(
                hits.at(ev.column, ev.row),
                Some(Target::SubtaskList | Target::SubtaskRow(_))
            ) {
                app.sub_scroll = if ev.kind == MouseEventKind::ScrollDown {
                    (app.sub_scroll + 1).min(app.sub_max.get())
                } else {
                    app.sub_scroll.saturating_sub(1)
                };
                return None;
            }
            // Over the thread the wheel scrolls the thread, not the brigade's selection.
            if matches!(
                hits.at(ev.column, ev.row),
                Some(
                    Target::ThreadText
                        | Target::ToolRun(_)
                        | Target::ToolOutput(_)
                        | Target::Turn(_)
                )
            ) {
                app.scroll_thread(ev.kind == MouseEventKind::ScrollUp, THREAD_WHEEL);
                return None;
            }
            // Over an order's details the wheel scrolls them.
            if matches!(hits.at(ev.column, ev.row), Some(Target::OrderBody)) {
                app.scroll_order(ev.kind == MouseEventKind::ScrollUp, THREAD_WHEEL);
                return None;
            }
            // Over a notice's text the wheel scrolls it.
            if matches!(
                hits.at(ev.column, ev.row),
                Some(Target::NoticeBody | Target::Url(_))
            ) {
                app.scroll_notice(ev.kind == MouseEventKind::ScrollUp, THREAD_WHEEL);
                return None;
            }
            if app.toggles.tab == Tab::Brigade {
                app.scroll_brigade(ev.kind == MouseEventKind::ScrollDown);
                return None;
            }
            // The arrow keys are the open box's.
            if app.takes_text() {
                return None;
            }
            let code = if ev.kind == MouseEventKind::ScrollDown {
                KeyCode::Down
            } else {
                KeyCode::Up
            };
            return on_key(app, m, plain(code));
        }
        MouseEventKind::Down(MouseButton::Left) => {}
        _ => return None,
    }
    if app.help {
        app.help = false;
        return None;
    }
    let t = hits.at(ev.column, ev.row)?.clone();
    let double = app
        .last_click
        .as_ref()
        .is_some_and(|(prev, at)| *prev == t && now.duration_since(*at) <= DOUBLE_CLICK);
    // A double click is consumed: a third click starts over.
    app.last_click = if double { None } else { Some((t.clone(), now)) };
    app.status.clear();
    match t {
        Target::Help => {
            app.help = true;
            None
        }
        Target::Reload => {
            app.input = Input::Confirm(Pending::Reload);
            None
        }
        Target::Tab(tab) => {
            app.toggles.tab = tab;
            None
        }
        Target::Levels(l) => {
            if app.toggles.levels != l {
                app.set_levels(m, l);
            }
            None
        }
        Target::View(v) => {
            app.toggles.view = v;
            None
        }
        Target::Strip(t) => {
            app.pick_strip(m, t);
            None
        }
        // Only drawn while the dialog is open, which takes the clicks above.
        Target::SetStyle(_)
        | Target::SetCol(_)
        | Target::SetRow(_)
        | Target::SetMove(..)
        | Target::SetSave
        | Target::SetCancel => None,
        Target::Group(g) => {
            app.toggle_group(m, &g);
            None
        }
        Target::Focus(on) => {
            app.set_focus(m, on);
            None
        }
        Target::Style(s) => {
            app.toggles.style = s;
            None
        }
        Target::ThreadSize(s) => {
            app.toggles.thread = s;
            None
        }
        Target::WriteBox => on_brigade(app, m, plain(KeyCode::Char('i'))),
        Target::OpenBox => None,
        Target::ToolRun(key) => {
            if !app.tool_runs.remove(&key) {
                app.tool_runs.insert(key);
            }
            None
        }
        Target::ToolOutput(key) => {
            if !app.tool_outs.remove(&key) {
                app.tool_outs.insert(key);
            }
            None
        }
        Target::Row(key) => {
            if app.sel_brigade.as_ref() != Some(&key) {
                app.reset_thread_view();
            }
            // The at-rest row has nothing but its cooks: the first click opens or folds it.
            let rest = matches!(key, NodeKey::Rest(_));
            if rest && !double {
                let fold = !app.folded(&key);
                app.set_folded(key.clone(), fold);
            }
            app.sel_brigade = Some(key);
            app.sync(m);
            if double && !rest {
                on_brigade(app, m, plain(KeyCode::Enter))
            } else {
                None
            }
        }
        Target::Checks(t) => {
            app.toggles.tab = Tab::Inspector;
            if app.sel_insp_tenant.as_ref() != Some(&t) {
                app.sel_insp_tenant = Some(t.clone());
                app.sel_insp_key = None;
                app.sel_insp_row = 0;
            }
            if app.toggles.insp_tree {
                app.insp_select(m, &super::inspector::RowKey::Tenant(t));
            }
            None
        }
        Target::PassRow(qid) => {
            app.toggles.tab = Tab::Pass;
            app.sel_pass = Some(qid);
            app.sync(m);
            // As on the brigade: a double click opens the asker's pane in herdr (`o`).
            double.then_some(Act::Open(qid))
        }
        Target::PassOption { qid, n } => {
            app.sel_pass = Some(qid);
            app.sync(m);
            (app.sel_pass == Some(qid))
                .then(|| on_pass(app, m, plain(KeyCode::Char((b'0' + n) as char))))?
        }
        Target::NoticeRow(id) => {
            app.toggles.tab = Tab::Pass;
            app.pick_pass(Some(PassItem::Notice(id)));
            app.sync(m);
            let n = app.notice(m)?;
            (double && n.notice.id == id).then_some(Act::Focus(n.notice.agent_id))
        }
        Target::NoticeOption { id, n } => {
            app.pick_pass(Some(PassItem::Notice(id)));
            app.sync(m);
            (app.sel_notice == Some(id))
                .then(|| on_pass(app, m, plain(KeyCode::Char((b'0' + n) as char))))?
        }
        Target::NoticeBody | Target::OrderBody => None,
        Target::OrderRow(id) => {
            app.sel_order = Some(id);
            app.sync(m);
            // As elsewhere: a double click opens the pane (`o`).
            (double && app.sel_order == Some(id))
                .then(|| super::orders::on_key(app, m, plain(KeyCode::Char('o'))))?
        }
        Target::OrderTenant(t) => {
            app.toggles.orders_pick = t;
            app.sync(m);
            None
        }
        Target::OrdersCards(on) => {
            app.toggles.orders_cards = on;
            None
        }
        Target::OrdersRight(on) => {
            app.toggles.orders_right = on;
            None
        }
        Target::OrderKey(c) => super::orders::on_key(
            app,
            m,
            plain(if c == '⏎' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            }),
        ),
        Target::Url(url) => crate::subtasks::is_web_url(&url).then_some(Act::OpenUrl(url)),
        Target::PassKey(c) => on_pass(
            app,
            m,
            plain(if c == '⏎' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            }),
        ),
        Target::PlanItem { qid, idx } => {
            app.sel_pass = Some(qid);
            app.sync(m);
            let c = char::from_digit(idx, 10)?;
            (app.sel_pass == Some(qid)).then(|| on_pass(app, m, plain(KeyCode::Char(c))))?
        }
        Target::HistoryRow(i) => {
            app.sel_history = i.min(m.history.len().saturating_sub(1));
            None
        }
        Target::InspTenant(t) => {
            if app.sel_insp_tenant.as_ref() != Some(&t) {
                app.sel_insp_tenant = Some(t);
                let rows = app.insp_rows(m);
                app.insp_pick(&rows, 0);
            }
            None
        }
        Target::InspRow(k) => {
            let rows = app.insp_rows(m);
            let i = (0..rows.len()).find(|&i| super::inspector::key_of(&rows, i) == k)?;
            app.insp_pick(&rows, i);
            if !double {
                return None;
            }
            // An escalation waiting for the author: answer it on the pass; else open the run.
            if let Some(qid) = app
                .insp_row(m)
                .and_then(|r| super::inspector::open_question(m, &r))
            {
                // Snoozed: not in the pass's list; the pass would select another question.
                if !m.pass.iter().any(|r| r.qid == qid) {
                    app.status = format!(
                        "pass #{qid} is snoozed{}",
                        super::inspector::snoozed_till(m, qid)
                    );
                    return None;
                }
                app.toggles.tab = Tab::Pass;
                app.sel_pass = Some(qid);
                app.sync(m);
                return None;
            }
            on_inspector(app, m, plain(KeyCode::Enter))
        }
        Target::InspKey(c) => on_inspector(app, m, plain(KeyCode::Char(c))),
        Target::InspTree(on) => {
            if app.toggles.insp_tree != on {
                app.insp_flip_mode(m);
            }
            None
        }
        Target::InspPauseAll => Some(app.insp_pause_all(m)),
        Target::InspFold(k) => {
            let rows = app.insp_rows(m);
            let i = (0..rows.len()).find(|&i| super::inspector::key_of(&rows, i) == k)?;
            app.insp_pick(&rows, i);
            app.insp_fold(m);
            None
        }
        Target::InspView(problems) => {
            if app.toggles.insp_problems != problems {
                app.insp_flip_view(m);
            }
            None
        }
        Target::Session(c) => on_brigade(app, m, plain(KeyCode::Char(c))),
        Target::SideTab(t) => {
            app.side = Some(t);
            None
        }
        Target::SubtaskList | Target::ThreadText => None,
        Target::Turn(text) => double.then_some(Act::Copy(text.to_string())),
        Target::SubtaskRow(i) => {
            let n = app.selected_node(m)?;
            let row = subtask_rows(m, &n).into_iter().nth(i)?;
            let url = m.subtasks_of(&n)?.items.get(row.idx)?.url.clone()?;
            crate::subtasks::is_web_url(&url).then_some(Act::OpenUrl(url))
        }
    }
}

fn on_input(app: &mut App, k: KeyEvent) -> Option<Act> {
    let input = std::mem::take(&mut app.input);
    if let Input::Confirm(p) = input {
        if command_key(k).code != KeyCode::Char('y') {
            app.status = "canceled".into();
            return None;
        }
        return Some(match p {
            Pending::Stop { agent, .. } => Act::Stop(agent),
            Pending::Restart { agent, .. } => Act::Restart(agent),
            Pending::Autonomy { tenant, mode } => Act::Autonomy { tenant, mode },
            Pending::PlanReject { qid } => Act::PlanReject { qid },
            Pending::Reload => Act::Reload,
        });
    }
    if let Input::Filter(mut t) = input {
        match k.code {
            KeyCode::Char(c) => t.push(c),
            KeyCode::Backspace => {
                t.pop();
            }
            KeyCode::Esc => {
                app.filter.clear();
                return None;
            }
            KeyCode::Enter => return None,
            _ => {}
        }
        app.filter = t.clone();
        app.input = Input::Filter(t);
        return None;
    }
    let plain_enter = k.code == KeyCode::Enter
        && !k
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
    // An image key: caught before the editor (which would take ctrl+v for a page down).
    if k.code == KeyCode::Char('v')
        && k.modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        app.input = input;
        return image_paste(app);
    }
    // Ctrl+S puts the text aside while another goes first (as in Claude Code's prompt).
    if k.code == KeyCode::Char('s') && k.modifiers.contains(KeyModifiers::CONTROL) {
        app.input = input;
        app.stash_flip();
        return None;
    }
    match k.code {
        KeyCode::Esc => {
            app.input = input;
            app.park();
            None
        }
        _ if plain_enter => {
            let sent = input.clone();
            let act = send(app, input);
            if act.is_some() {
                app.unstash_after_send(&sent);
            }
            act
        }
        _ => {
            app.input = input;
            if let Some(e) = app.input.editor_mut() {
                e.key(k);
            }
            None
        }
    }
}

/// ⏎ in a box: the act it sends, or none (the box stays open when there is nothing to send).
fn send(app: &mut App, input: Input) -> Option<Act> {
    let t = input
        .editor()
        .map(|e| e.text().trim().to_string())
        .unwrap_or_default();
    if t.is_empty() {
        // Nothing to send: the box stays open.
        app.input = input;
        return None;
    }
    match input {
        // A multi question's text goes with the options checked on the board.
        Input::Answer { qid, .. } => {
            let options = app.multi_checked(qid);
            let reply = if options.is_empty() {
                Reply::Text(t)
            } else {
                Reply::Many {
                    options,
                    text: Some(t),
                }
            };
            Some(Act::Answer { qid, reply })
        }
        Input::Message { agent, .. } => Some(Act::Message { agent, text: t }),
        Input::Chef(_) => Some(Act::Chef(t)),
        Input::Assign { tenant, .. } => {
            let (task, note) = match t.split_once(char::is_whitespace) {
                Some((task, note)) => (task.to_string(), Some(note.trim().to_string())),
                None => (t, None),
            };
            Some(Act::Assign { tenant, task, note })
        }
        Input::Comment { qid, .. } => Some(Act::PlanReturn { qid, comment: t }),
        Input::Notice { id, .. } => Some(Act::NoticeAnswer {
            id,
            option: None,
            text: Some(t),
        }),
        Input::Triage {
            tenant,
            job,
            check,
            ok,
            ..
        } => Some(Act::Triage {
            tenant,
            job,
            check,
            ok,
            why: t,
        }),
        Input::None | Input::Filter(_) | Input::Confirm(_) => None,
    }
}

/// An image key (alt+v; ctrl+v where the terminal lets it through) or a paste with no text in
/// the open box: every box saves the clipboard's image to a file whose path goes into the text
/// (`Act::SaveImage`), as Claude Code pastes an image (spec 2026-12-12-kitchen-image-paste,
/// "One way for every box"); the filter ignores it.
fn image_paste(app: &mut App) -> Option<Act> {
    let key = app.input.draft_key()?;
    app.status = "saving the clipboard's image…".into();
    Some(Act::SaveImage(key))
}

/// A bracketed paste: into the open box whole (the editor's newline rule applies); the filter
/// takes it as one line; with nothing open it is dropped. A paste with no text is an image
/// paste.
pub fn on_paste(app: &mut App, s: &str) -> Option<Act> {
    if s.is_empty() {
        return image_paste(app);
    }
    if let Input::Filter(t) = &mut app.input {
        t.push_str(&s.replace("\r\n", " ").replace(['\r', '\n'], " "));
        app.filter = t.clone();
    } else if let Some(e) = app.input.editor_mut() {
        e.paste(s);
    }
    None
}

/// The agent whose thread the board reads: the selected row's, while the panel is open on
/// the brigade tab (a commis has no session of its own).
pub fn thread_agent(app: &App, m: &Model) -> Option<i64> {
    // The inspector shows the cook of the selected job's newest run.
    if app.toggles.tab == Tab::Inspector {
        return app.insp_row(m)?.agent;
    }
    if app.toggles.tab != Tab::Brigade || app.toggles.thread == ThreadSize::Hide {
        return None;
    }
    let n = app.selected_node(m)?;
    if n.role == NodeRole::Commis {
        return None;
    }
    n.agent_id
}

/// Into `key`'s level (one-level mode), on its first child (the head row is the level).
fn drill_into(app: &mut App, m: &Model, key: NodeKey) {
    app.drill.push(key);
    app.sel_brigade = None;
    app.last_brigade_idx = 1;
    app.sync(m);
}

/// What ⏎ does on the selected brigade row, as the thread header's hint reads it.
pub fn enter_hint(app: &App, m: &Model) -> &'static str {
    let Some(key) = app.sel_brigade.as_ref() else {
        return "open in herdr";
    };
    if matches!(key, NodeKey::Rest(_)) {
        return if app.folded(key) { "unfold" } else { "fold" };
    }
    if app.toggles.levels == Levels::One {
        if app.is_head(key) {
            if !app.drill.is_empty() {
                return "up a level";
            }
        } else if shown_tree(app, m)
            .as_ref()
            .and_then(|t| find(t, key))
            .is_some_and(|n| !n.children.is_empty())
        {
            return "open";
        }
    }
    "open in herdr"
}

/// `n` / `N`: the next (previous) row that needs the author, in tree order, wrapping;
/// unfolds its ancestors (tree) or drills to its level (one level).
fn jump_needs(app: &mut App, m: &Model, forward: bool) {
    // Each node that needs the author with the keys of its ancestors, root first.
    fn walk(n: &Node, up: &mut Vec<NodeKey>, out: &mut Vec<(NodeKey, Vec<NodeKey>)>) {
        if n.needs {
            out.push((n.key.clone(), up.clone()));
        }
        up.push(n.key.clone());
        for c in &n.children {
            walk(c, up, out);
        }
        up.pop();
    }
    let mut all = vec![];
    if let Some(tree) = shown_tree(app, m) {
        walk(&tree, &mut vec![], &mut all);
    }
    if all.is_empty() {
        app.status = "nothing needs you".into();
        return;
    }
    let at = all
        .iter()
        .position(|(k, _)| Some(k) == app.sel_brigade.as_ref());
    let i = match (at, forward) {
        (Some(i), true) => (i + 1) % all.len(),
        (Some(i), false) => (i + all.len() - 1) % all.len(),
        (None, true) => 0,
        (None, false) => all.len() - 1,
    };
    let (key, ups) = all.swap_remove(i);
    match app.toggles.levels {
        Levels::All | Levels::Tenants => {
            for k in &ups {
                app.collapsed.remove(k);
            }
            if app.toggles.levels == Levels::Tenants {
                // The strip picks the tenant the row is in (the chef's own rows: the chef).
                let tree = shown_tree(app, m);
                let in_tenant = |k: &NodeKey| {
                    tree.as_ref()
                        .and_then(|t| find(t, k))
                        .filter(|n| is_tenant(n))
                };
                app.toggles.strip_pick = ups
                    .iter()
                    .chain(std::iter::once(&key))
                    .find_map(in_tenant)
                    .and_then(|n| n.tenant.clone());
            }
        }
        Levels::One => app.drill = ups.into_iter().skip(1).collect(),
    }
    if app.sel_brigade.as_ref() != Some(&key) {
        app.reset_thread_view();
    }
    app.sel_brigade = Some(key);
    app.sync(m);
}

/// One drill level up (one-level mode), landing on the node we came from.
fn go_up(app: &mut App, m: &Model) {
    if let Some(k) = app.drill.pop() {
        app.sel_brigade = Some(k);
        app.sync(m);
    }
}

/// ← / →. Tree (table, all levels): fold / unfold, then parent / first child. One level in
/// the table: up a level / into the selected node. Cards: the previous / next card.
fn arrow_lr(app: &mut App, m: &Model, right: bool) {
    let Some(tree) = shown_tree(app, m) else {
        return;
    };
    let cards = app.toggles.view == View::Cards;
    // In the strip mode the tree is the picked item's.
    let tree = match app.toggles.levels {
        _ if cards => tree,
        Levels::Tenants => block_tree(app, strip_base(app, &tree)),
        Levels::All => block_tree(app, tree),
        Levels::One => tree,
    };
    let Some(key) = app.sel_brigade.clone() else {
        return;
    };
    let Some(node) = find(&tree, &key) else {
        return;
    };
    let has_kids = !node.children.is_empty();
    match (app.toggles.levels, cards) {
        (Levels::One, true) => app.move_brigade(m, if right { 1 } else { -1 }),
        (Levels::One, false) if right => {
            if has_kids && !app.is_head(&key) {
                drill_into(app, m, key);
            }
        }
        (Levels::One, false) => go_up(app, m),
        (Levels::All | Levels::Tenants, true) => {
            // The top-level cards (the root's children); the one holding the selection.
            let tops: Vec<&Node> = tree.children.iter().collect();
            let cur = tops.iter().position(|c| find(c, &key).is_some());
            let next = match (cur, right) {
                (Some(i), true) => (i + 1).min(tops.len().saturating_sub(1)),
                (Some(i), false) => i.saturating_sub(1),
                (None, true) => 0,
                (None, false) => return,
            };
            if let Some(c) = tops.get(next) {
                app.sel_brigade = Some(c.key.clone());
                app.sync(m);
            }
        }
        (Levels::All | Levels::Tenants, false) => {
            let folded = app.folded(&key);
            if right {
                if has_kids && folded {
                    app.set_folded(key, false);
                } else if let Some(c) = node.children.first().filter(|_| has_kids) {
                    app.sel_brigade = Some(c.key.clone());
                    app.sync(m);
                }
            } else if has_kids && !folded {
                app.set_folded(key, true);
            } else if let Some(p) = parent_of(&tree, &key) {
                app.sel_brigade = Some(p.key.clone());
                app.sync(m);
            }
        }
    }
}

/// ↑↓ in the all-levels card grid: to the card one grid row up or down (a cook picked inside
/// a card moves with its card); above the top row is the chef line, the tree's root.
fn card_rows(app: &mut App, m: &Model, down: bool) {
    let Some(tree) = shown_tree(app, m) else {
        return;
    };
    let tops: Vec<&Node> = tree.children.iter().collect();
    if tops.is_empty() {
        return;
    }
    let cols = app.grid_cols.get().max(1);
    let key = app.sel_brigade.clone();
    let cur = key
        .as_ref()
        .and_then(|k| tops.iter().position(|c| find(c, k).is_some()));
    let next = match (cur, down) {
        (None, true) => Some(tops[0].key.clone()),
        (None, false) => None,
        (Some(i), false) if i < cols => Some(tree.key.clone()),
        (Some(i), false) => Some(tops[i - cols].key.clone()),
        // The last grid row may be short: down from above it lands on its last card.
        (Some(i), true) if i / cols < (tops.len() - 1) / cols => {
            Some(tops[(i + cols).min(tops.len() - 1)].key.clone())
        }
        (Some(i), true) => Some(tops[i].key.clone()),
    };
    if let Some(k) = next {
        app.sel_brigade = Some(k);
        app.sync(m);
    }
}

/// Keys in the settings dialog: Tab / ↑↓ move between sections and tenants, space or ←→
/// flip the style, ←→ pick a column and space show / hide it, shift+↑↓ or K / J move a
/// tenant, ⏎ saves, esc cancels.
fn on_settings(app: &mut App, m: &Model, k: KeyEvent) {
    let Some(s) = app.settings.as_mut() else {
        return;
    };
    let n = s.order.len();
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    let first_col = SetAt::Col(Col::ALL[0]);
    let after_cols = if n > 0 { SetAt::Order(0) } else { SetAt::Style };
    match (k.code, s.at) {
        (KeyCode::Esc, _) => app.settings = None,
        (KeyCode::Enter, _) => app.save_settings(m),
        (KeyCode::Tab, SetAt::Style) => s.at = first_col,
        (KeyCode::Tab, SetAt::Col(_)) => s.at = after_cols,
        (KeyCode::Tab, SetAt::Order(_)) => s.at = SetAt::Style,
        (KeyCode::BackTab, SetAt::Style) => s.at = after_cols,
        (KeyCode::BackTab, SetAt::Col(_)) => s.at = SetAt::Style,
        (KeyCode::BackTab, SetAt::Order(_)) => s.at = first_col,
        (KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right, SetAt::Style) => {
            s.style = if s.style == TenantStyle::Short {
                TenantStyle::Full
            } else {
                TenantStyle::Short
            };
        }
        (KeyCode::Down | KeyCode::Char('j'), SetAt::Style) if !shift => s.at = first_col,
        (KeyCode::Left | KeyCode::Char('h'), SetAt::Col(c)) => s.at = SetAt::Col(c.step(-1)),
        (KeyCode::Right | KeyCode::Char('l'), SetAt::Col(c)) => s.at = SetAt::Col(c.step(1)),
        (KeyCode::Char(' '), SetAt::Col(c)) => s.cols.flip(c),
        (KeyCode::Up | KeyCode::Char('k'), SetAt::Col(_)) => s.at = SetAt::Style,
        (KeyCode::Down | KeyCode::Char('j'), SetAt::Col(_)) if !shift => s.at = after_cols,
        (KeyCode::Up, SetAt::Order(i)) if shift => s.shift(i, true),
        (KeyCode::Down, SetAt::Order(i)) if shift => s.shift(i, false),
        (KeyCode::Char('K'), SetAt::Order(i)) => s.shift(i, true),
        (KeyCode::Char('J'), SetAt::Order(i)) => s.shift(i, false),
        (KeyCode::Up | KeyCode::Char('k'), SetAt::Order(0)) => s.at = first_col,
        (KeyCode::Up | KeyCode::Char('k'), SetAt::Order(i)) => s.at = SetAt::Order(i - 1),
        (KeyCode::Down | KeyCode::Char('j'), SetAt::Order(i)) => {
            s.at = SetAt::Order((i + 1).min(n.saturating_sub(1)))
        }
        _ => {}
    }
}

/// Why compact and restart wait (`None`: the agent rests). A slash command typed into a
/// working pane would cut its turn short; a dialog takes no prompt; an asleep pane has no Claude.
pub fn busy_why(d: Disp) -> Option<&'static str> {
    match d {
        Disp::Working => Some("is at work: compact and restart wait until it rests"),
        Disp::Waiting => Some("is waiting on a dialog: answer it first"),
        Disp::Asleep => Some("is asleep: write to it to wake it first"),
        _ => None,
    }
}

/// Why the session button `c` (`C` compact, `R` restart) cannot act on `n`'s agent: its kind
/// has no such command (canvas `Thread` prop `plain`). Restart is its clear command, then the
/// role, which every kind can be given.
pub fn unsupported_why(n: &Node, c: char) -> Option<String> {
    use crate::agent::PaneCommand;
    let command = match c {
        'C' => PaneCommand::Compact,
        _ => PaneCommand::Clear,
    };
    let can = crate::agent::kind(&n.kind).command(&command).is_some();
    (!can && n.agent_id.is_some()).then(|| format!("not supported by {}", n.kind))
}

/// The session buttons the thread title offers for `n`: `C` compact for any agent with a
/// pane, `R` restart for the chef and a sous.
pub fn session_keys(n: &Node) -> &'static [char] {
    match (n.agent_id, n.role) {
        (None, _) | (_, NodeRole::Commis) => &[],
        (_, NodeRole::Chef | NodeRole::Sous) => &['C', 'R'],
        _ => &['C'],
    }
}

fn on_brigade(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    if app.toggles.view == View::Cards
        && app.toggles.levels != Levels::One
        && matches!(
            k.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Char('j' | 'k')
        )
    {
        card_rows(app, m, matches!(k.code, KeyCode::Down | KeyCode::Char('j')));
        return None;
    }
    // In the one-level card grid ↑↓ move by whole grid rows.
    let step = if app.toggles.view == View::Cards && app.toggles.levels == Levels::One {
        app.grid_cols.get().max(1) as isize
    } else {
        1
    };
    match k.code {
        KeyCode::Up | KeyCode::Char('k') => app.move_brigade(m, -step),
        KeyCode::Down | KeyCode::Char('j') => app.move_brigade(m, step),
        KeyCode::Left | KeyCode::Right => {
            arrow_lr(app, m, k.code == KeyCode::Right);
            return None;
        }
        KeyCode::Char('t') => {
            app.toggles.thread = match app.toggles.thread {
                ThreadSize::Half => ThreadSize::Full,
                ThreadSize::Full => ThreadSize::Hide,
                ThreadSize::Hide => ThreadSize::Half,
            };
            return None;
        }
        KeyCode::Char('s') => {
            if let Some(n) = app.selected_node(m) {
                let tabs = side_tabs(m, &n);
                if tabs.len() > 1 {
                    let cur = app.side_view(m, &n);
                    app.side = tabs.into_iter().find(|t| Some(*t) != cur);
                }
            }
            return None;
        }
        KeyCode::Char('f') => {
            app.tools_open = !app.tools_open;
            app.tool_runs.clear();
            return None;
        }
        KeyCode::PageUp => {
            app.scroll_thread(true, THREAD_PAGE);
            return None;
        }
        KeyCode::PageDown => {
            app.scroll_thread(false, THREAD_PAGE);
            return None;
        }
        KeyCode::Char('l') => {
            let next = match app.toggles.levels {
                Levels::All => Levels::One,
                Levels::One => Levels::Tenants,
                Levels::Tenants => Levels::All,
            };
            app.set_levels(m, next);
        }
        KeyCode::Char(c @ ('[' | ']')) if app.toggles.levels == Levels::Tenants => {
            let items = strip_items(app, m);
            let at = items
                .iter()
                .position(|t| *t == app.toggles.strip_pick)
                .unwrap_or(0);
            let n = items.len();
            let next = if c == ']' {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            };
            app.pick_strip(m, items[next].clone());
            return None;
        }
        KeyCode::Char('F') => {
            let on = !app.toggles.focus;
            app.set_focus(m, on);
            return None;
        }
        KeyCode::Char(c @ ('n' | 'N')) => {
            jump_needs(app, m, c == 'n');
            return None;
        }
        KeyCode::Char('v') => {
            app.toggles.view = if app.toggles.view == View::Table {
                View::Cards
            } else {
                View::Table
            }
        }
        KeyCode::Char('c') => {
            app.toggles.style = match app.toggles.style {
                Style::A => Style::B,
                Style::B => Style::C,
                Style::C => Style::A,
            }
        }
        KeyCode::Backspace if app.toggles.levels == Levels::One => go_up(app, m),
        _ => {}
    }
    let node = app.selected_node(m)?;
    let agent = node.agent_id;
    match k.code {
        KeyCode::Char('e') => {
            let fold = !app.folded(&node.key);
            app.set_folded(node.key, fold);
            None
        }
        KeyCode::Enter if node.role == NodeRole::Rest => {
            let fold = !app.folded(&node.key);
            app.set_folded(node.key, fold);
            None
        }
        KeyCode::Enter => {
            let tree = shown_tree(app, m)?;
            let has_children = find(&tree, &node.key).is_some_and(|n| !n.children.is_empty());
            if app.toggles.levels == Levels::One {
                if app.is_head(&node.key) {
                    // The head goes up; the top level's head (the chef) has nothing above.
                    if !app.drill.is_empty() {
                        go_up(app, m);
                        return None;
                    }
                } else if has_children {
                    drill_into(app, m, node.key.clone());
                    return None;
                }
            }
            if node.role == NodeRole::Commis {
                return parent_of(&m.tree, &node.key)
                    .and_then(|p| p.agent_id)
                    .map(Act::Focus);
            }
            if agent.is_none() {
                app.status = "nothing to open here".into();
            }
            agent.map(Act::Focus)
        }
        KeyCode::Char('a') => {
            let row = m.pass.iter().find(|r| Some(r.agent_id) == agent);
            match row {
                Some(r) => {
                    app.sel_pass = Some(r.qid);
                    app.toggles.tab = Tab::Pass;
                    app.sync(m);
                }
                None => app.status = "no question from this agent".into(),
            }
            None
        }
        KeyCode::Char('m' | 'i') if node.role != NodeRole::Commis => {
            match agent {
                Some(a) => app.open(Input::Message {
                    agent: a,
                    text: Editor::new(true),
                }),
                // The top row with no chef yet: the first message starts it.
                None if node.role == NodeRole::Kitchen => app.open(Input::Chef(Editor::new(true))),
                None => {}
            }
            None
        }
        KeyCode::Char('r') if node.role == NodeRole::Cook => agent.map(Act::NudgeRetro),
        KeyCode::Char(c @ ('C' | 'R')) => {
            let (Some(a), true) = (agent, node.role != NodeRole::Commis) else {
                app.status = "only an agent with a pane is compacted or restarted".into();
                return None;
            };
            let chef = node.role == NodeRole::Chef;
            if c == 'R' && !chef && node.role != NodeRole::Sous {
                app.status = "only the chef and a sous are restarted; C compacts a cook".into();
                return None;
            }
            if let Some(why) = unsupported_why(&node, c) {
                app.status = format!("{}: {why}", node.name);
                return None;
            }
            if let Some(why) = busy_why(node.disp) {
                app.status = format!("{} {why}", node.name);
                return None;
            }
            if c == 'C' {
                return Some(Act::Compact(a));
            }
            app.input = Input::Confirm(Pending::Restart {
                agent: a,
                name: node.name.clone(),
                chef,
            });
            None
        }
        KeyCode::Char('x') => {
            if node.role == NodeRole::Cook
                && let Some(a) = agent
            {
                app.input = Input::Confirm(Pending::Stop {
                    agent: a,
                    name: node.name.clone(),
                });
            } else {
                app.status = "only cooks are stopped from the board".into();
            }
            None
        }
        KeyCode::Char('S') => match (node.role, &node.tenant) {
            (NodeRole::Tenant, Some(t)) => Some(Act::StartSous(t.clone())),
            (NodeRole::Sous, _) => {
                app.status = "the sous is already running".into();
                None
            }
            _ => None,
        },
        KeyCode::Char('A') => {
            // Any row of a tenant (its sous, a cook, a commis, the inspector) assigns to its sous.
            if let Some(t) = &node.tenant {
                app.open(Input::Assign {
                    tenant: t.clone(),
                    text: Editor::new(false),
                });
            }
            None
        }
        KeyCode::Char('M') => {
            if let (Some(t), Some(a)) = (&node.tenant, node.autonomy)
                && matches!(node.role, NodeRole::Tenant | NodeRole::Sous)
            {
                app.input = Input::Confirm(Pending::Autonomy {
                    tenant: t.clone(),
                    mode: next_autonomy(a),
                });
            }
            None
        }
        _ => None,
    }
}

/// Keys on a selected notice (canvas `PassNotice`): ⏎ reads one without options, a digit picks
/// an option, `i` writes back on any. No snooze and nothing to hand to the sous.
fn on_notice(app: &mut App, n: &NoticeRow, k: KeyEvent) -> Option<Act> {
    match k.code {
        KeyCode::PageUp | KeyCode::PageDown => {
            app.scroll_notice(k.code == KeyCode::PageUp, THREAD_PAGE);
            return None;
        }
        KeyCode::Char('o') => return Some(Act::Focus(n.notice.agent_id)),
        _ => {}
    }
    let id = n.notice.id;
    if app.notice_sent(id) {
        return None;
    }
    let options = n.notice.options.len();
    match k.code {
        KeyCode::Enter if options == 0 => Some(Act::NoticeRead(id)),
        KeyCode::Enter => {
            app.status = "pick an option with its digit or a click, or i to type".into();
            None
        }
        KeyCode::Char(c @ '1'..='9') if usize::from(c as u8 - b'0') <= options => {
            Some(Act::NoticeAnswer {
                id,
                option: Some(c as u8 - b'0'),
                text: None,
            })
        }
        // On the answer of an order the words send the order back to work.
        KeyCode::Char('i') => {
            app.open(Input::Notice {
                id,
                text: Editor::new(true),
            });
            None
        }
        _ => None,
    }
}

fn on_pass(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    match k.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.move_pass(m, -1, false);
            return None;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.move_pass(m, 1, false);
            return None;
        }
        KeyCode::Char('n') => {
            app.move_pass(m, 1, true);
            return None;
        }
        _ => {}
    }
    if let Some(n) = app.notice(m) {
        return on_notice(app, n, k);
    }
    let qid = app.sel_pass?;
    let row = m.pass.iter().find(|r| r.qid == qid)?;
    // Decided, on its way: nothing more to do with it.
    if app.sent(qid).is_some() {
        return None;
    }
    if row.undelivered {
        return (k.code == KeyCode::Enter).then_some(Act::PlanDeliver(qid));
    }
    let q = m.questions.get(&qid)?;
    if q.kind == QKind::Plan {
        let all: BTreeSet<u32> = m
            .plan_items
            .get(&qid)
            .map(|v| v.iter().map(|i| i.idx).collect())
            .unwrap_or_default();
        return match k.code {
            KeyCode::Char(c @ '1'..='9') => {
                let n = c as u32 - '0' as u32;
                if all.contains(&n) {
                    let set = app.plan_unchecked.entry(qid).or_default();
                    if !set.remove(&n) {
                        set.insert(n);
                    }
                }
                None
            }
            KeyCode::Char(' ') => {
                let set = app.plan_unchecked.entry(qid).or_default();
                *set = if set.is_empty() { all } else { BTreeSet::new() };
                None
            }
            KeyCode::Enter => {
                let items = app.checked_items(m, qid);
                if items.is_empty() {
                    app.status = "no items checked (1-9 toggles one, space toggles all)".into();
                    return None;
                }
                Some(Act::PlanApprove { qid, items })
            }
            KeyCode::Char('e') => {
                app.open(Input::Comment {
                    qid,
                    text: Editor::new(true),
                });
                None
            }
            KeyCode::Char('x') => {
                app.input = Input::Confirm(Pending::PlanReject { qid });
                None
            }
            KeyCode::Char('z') => Some(Act::Snooze(qid)),
            _ => None,
        };
    }
    // An `ask` whose answer came back undelivered: kitchen's options (canvas `Pass` prop `ask`).
    if q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed && !row.delegated
    {
        return match k.code {
            KeyCode::Char('1') => Some(Act::ResendAsk(qid)),
            KeyCode::Char('2' | 's') => Some(Act::Delegate(qid)),
            KeyCode::Char('3') => Some(Act::DropAsk(qid)),
            KeyCode::Char('o') => Some(Act::Open(qid)),
            KeyCode::Char('z') => Some(Act::Snooze(qid)),
            _ => None,
        };
    }
    if q.shown_as() == QKind::Multi && !row.delegated {
        match k.code {
            KeyCode::Char(c @ '1'..='9') => {
                let n = c as u8 - b'0';
                if usize::from(n) <= q.options.len() {
                    let set = app.multi_on.entry(qid).or_default();
                    if !set.remove(&n) {
                        set.insert(n);
                    }
                }
                return None;
            }
            KeyCode::Enter => {
                let options = app.multi_checked(qid);
                if options.is_empty() {
                    app.status =
                        "nothing checked (1-9 or a click toggles one, i adds a text)".into();
                    return None;
                }
                return Some(Act::Answer {
                    qid,
                    reply: Reply::Many {
                        options,
                        text: None,
                    },
                });
            }
            _ => {}
        }
    }
    let dialog = matches!(
        q.kind,
        QKind::Dialog | QKind::Multi | QKind::Check | QKind::Proposal | QKind::Ask
    ) && !row.delegated;
    match k.code {
        KeyCode::Char(c @ '1'..='9') if dialog => {
            let n = c as u8 - b'0';
            (usize::from(n) <= q.options.len()).then_some(Act::Answer {
                qid,
                reply: Reply::Option(n),
            })
        }
        KeyCode::Char('i') if dialog && q.type_option.is_some() => {
            app.open(Input::Answer {
                qid,
                text: Editor::new(true),
            });
            None
        }
        KeyCode::Char('o') => Some(Act::Open(qid)),
        // The sous asks a proposal: it cannot decide it.
        KeyCode::Char('s')
            if dialog
                && (!q.options.is_empty() || q.kind == QKind::Ask)
                && q.kind != QKind::Proposal =>
        {
            Some(Act::Delegate(qid))
        }
        KeyCode::Char('z') => Some(Act::Snooze(qid)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{Agent, QStatus, Question, Role};
    use crate::tui::model::{Inputs, TenantView, build_model};

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn ch(c: char) -> KeyEvent {
        key(KeyCode::Char(c))
    }

    fn agent(id: i64, role: Role, parent: Option<i64>) -> Agent {
        Agent {
            id,
            tenant: Some("a".into()),
            role,
            parent_id: parent,
            pane_id: format!("p{id}"),
            session_id: None,
            name: format!("{}{id}", role.as_str()),
            task_id: (role == Role::Cook).then(|| format!("T-{id}")),
            title: None,
            state: "idle".into(),
            cost_usd: 0.0,
            created_at: "2026-11-21T10:00:00+00:00".into(),
            closed_at: None,
            tokens: None,
            ctx_k: None,
            ctx_peak_k: None,
            job: None,
            model: None,
            effort: None,
            kind: "claude".into(),
            ctx_window: None,
        }
    }

    fn q(id: i64, agent_id: i64, kind: QKind, type_option: Option<u8>) -> Question {
        Question {
            id,
            tenant: "a".into(),
            agent_id,
            owner: "human".into(),
            kind,
            text: "Pick?".into(),
            options: if kind == QKind::Dialog {
                vec!["x".into(), "y".into()]
            } else {
                vec![]
            },
            type_option,
            raw: None,
            status: QStatus::Open,
            answer: None,
            asked_at: format!("2026-11-21T10:{:02}:00+00:00", id),
            snooze_until: None,
            notified_at: None,
            decision_delivered_at: None,
            multi: false,
        }
    }

    fn tenants(ids: &[&str]) -> Vec<TenantView> {
        ids.iter()
            .map(|id| TenantView {
                id: (*id).into(),
                priority: 1,
                autonomy: Autonomy::Command,
                max_cooks: 3,
                active_cooks: 0,
                budget_usd: 10.0,
                spent_today: None,
                tokens_today: None,
                retro_k: 200,
                badge: None,
                color: None,
                about: None,
                title: None,
                group: None,
            })
            .collect()
    }

    /// chef 1; tenant a: sous 5, cooks 7 (commis 9) and 8; tenant b without sous.
    fn model(questions: Vec<Question>) -> Model {
        let i = Inputs {
            agents: vec![
                agent(1, Role::Chef, None),
                agent(5, Role::Sous, None),
                agent(7, Role::Cook, None),
                agent(8, Role::Cook, None),
            ],
            commis: vec![agent(9, Role::Commis, Some(7))],
            human: questions,
            tenants: tenants(&["a", "b"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        build_model(&i, true, None)
    }

    fn select(app: &mut App, m: &Model, k: NodeKey) {
        app.sel_brigade = Some(k);
        app.sync(m);
    }

    #[test]
    fn enter_in_all_levels_focuses_agent_and_commis_focuses_its_cook() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Focus(8))
        );
        select(&mut app, &m, NodeKey::Agent(9));
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Focus(7))
        );
    }

    #[test]
    fn enter_in_one_level_drills_and_backspace_goes_up() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.sync(&m);
        let rows: Vec<NodeKey> = visible(&app, &m)
            .iter()
            .map(|r| r.node.key.clone())
            .collect();
        assert_eq!(
            rows,
            vec![
                NodeKey::Root,
                NodeKey::Agent(5),
                NodeKey::Tenant("b".into())
            ],
            "the chef heads its children"
        );
        select(&mut app, &m, NodeKey::Agent(5));
        assert_eq!(on_key(&mut app, &m, key(KeyCode::Enter)), None);
        assert_eq!(app.drill, vec![NodeKey::Agent(5)]);
        let rows: Vec<NodeKey> = visible(&app, &m)
            .iter()
            .map(|r| r.node.key.clone())
            .collect();
        assert_eq!(
            rows[..3],
            [NodeKey::Agent(5), NodeKey::Agent(7), NodeKey::Agent(8)]
        );
        on_key(&mut app, &m, key(KeyCode::Backspace));
        assert!(app.drill.is_empty());
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Agent(5)),
            "selection returns to where we came from"
        );
    }

    #[test]
    fn tenant_order_sorts_the_tenants_and_the_rest_follow_in_config_order() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.toggles.tenant_order = vec!["b".into(), "gone".into()];
        app.sync(&m);
        let rows: Vec<NodeKey> = visible(&app, &m)
            .iter()
            .map(|r| r.node.key.clone())
            .collect();
        assert_eq!(
            rows,
            vec![
                NodeKey::Root,
                NodeKey::Tenant("b".into()),
                NodeKey::Agent(5)
            ]
        );
        app.toggles.tenant_order = vec![];
        let rows: Vec<NodeKey> = visible(&app, &m)
            .iter()
            .map(|r| r.node.key.clone())
            .collect();
        assert_eq!(
            rows[1..],
            [NodeKey::Agent(5), NodeKey::Tenant("b".into())],
            "no order: config order"
        );
    }

    #[test]
    fn tenants_mode_shows_the_picked_tenants_tree_or_the_chefs_own() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::Tenants;
        app.sync(&m);
        let keys = |app: &App| {
            visible(app, &m)
                .iter()
                .map(|r| (r.depth, r.node.key.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            keys(&app),
            vec![(0, NodeKey::Root)],
            "the chef alone: no tenants under it"
        );
        assert!(
            !visible(&app, &m)[0].has_children,
            "its tenants are not its children here"
        );
        app.toggles.strip_pick = Some("a".into());
        assert_eq!(
            keys(&app),
            vec![
                (0, NodeKey::Agent(5)),
                (1, NodeKey::Agent(7)),
                (2, NodeKey::Agent(9)),
                (1, NodeKey::Agent(8)),
            ],
            "no inspector row while nothing asks there"
        );
        app.toggles.strip_pick = Some("gone".into());
        assert_eq!(
            keys(&app),
            vec![(0, NodeKey::Root)],
            "an unknown pick falls back to the chef"
        );
    }

    #[test]
    fn brackets_pick_the_next_strip_item_and_l_cycles_three_modes() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char('l')));
        on_key(&mut app, &m, key(KeyCode::Char('l')));
        assert_eq!(app.toggles.levels, Levels::Tenants);
        on_key(&mut app, &m, key(KeyCode::Char(']')));
        assert_eq!(
            (app.toggles.strip_pick.as_deref(), app.sel_brigade.clone()),
            (Some("a"), Some(NodeKey::Agent(5)))
        );
        on_key(&mut app, &m, key(KeyCode::Char(']')));
        assert_eq!(
            (app.toggles.strip_pick.as_deref(), app.sel_brigade.clone()),
            (Some("b"), Some(NodeKey::Tenant("b".into())))
        );
        on_key(&mut app, &m, key(KeyCode::Char(']')));
        assert_eq!(
            (app.toggles.strip_pick.as_deref(), app.sel_brigade.clone()),
            (None, Some(NodeKey::Root)),
            "wraps to the chef"
        );
        on_key(&mut app, &m, key(KeyCode::Char('[')));
        assert_eq!(app.toggles.strip_pick.as_deref(), Some("b"));
        on_key(&mut app, &m, key(KeyCode::Char('l')));
        assert_eq!(app.toggles.levels, Levels::All);
    }

    #[test]
    fn settings_reorder_the_tenants_and_switch_the_style_then_save() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.tab = Tab::History;
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char(',')));
        let s = app.settings.clone().expect("open on any tab");
        assert_eq!(
            (s.order.clone(), s.style, s.at),
            (
                vec!["a".to_string(), "b".into()],
                TenantStyle::Short,
                SetAt::Style
            )
        );
        on_key(&mut app, &m, key(KeyCode::Tab));
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Col(Col::Progress),
            "tab: the next section"
        );
        on_key(&mut app, &m, key(KeyCode::Tab));
        assert_eq!(app.settings.as_ref().unwrap().at, SetAt::Order(0));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.settings.as_ref().unwrap().at, SetAt::Order(1));
        on_key(
            &mut app,
            &m,
            KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT),
        );
        let s = app.settings.clone().unwrap();
        assert_eq!(
            (s.order.clone(), s.at),
            (vec!["b".to_string(), "a".into()], SetAt::Order(0)),
            "the tenant moves with the cursor"
        );
        on_key(&mut app, &m, key(KeyCode::Char('J')));
        assert_eq!(
            app.settings.as_ref().unwrap().order,
            vec!["a".to_string(), "b".into()]
        );
        on_key(&mut app, &m, key(KeyCode::Char('K')));
        on_key(&mut app, &m, key(KeyCode::Up));
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Col(Col::Progress),
            "up from the first tenant: the columns"
        );
        on_key(&mut app, &m, key(KeyCode::Up));
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Style,
            "up from the columns: the style"
        );
        on_key(&mut app, &m, key(KeyCode::Char(' ')));
        assert_eq!(
            app.toggles.tenant_style,
            TenantStyle::Short,
            "nothing applies before saving"
        );
        on_key(&mut app, &m, key(KeyCode::Enter));
        assert!(app.settings.is_none());
        assert_eq!(app.toggles.tenant_order, vec!["b".to_string(), "a".into()]);
        assert_eq!(app.toggles.tenant_style, TenantStyle::Full);
        assert_eq!(app.toggles.tab, Tab::History, "the tab stays");
    }

    #[test]
    fn esc_closes_the_settings_without_saving_and_clicks_work() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char(',')));
        on_key(&mut app, &m, key(KeyCode::Char(' ')));
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.settings.is_none());
        assert_eq!(app.toggles.tenant_style, TenantStyle::Short);
        on_key(&mut app, &m, key(KeyCode::Char(',')));
        let before = app.sel_brigade.clone();
        let mut tap =
            |t: Target| on_mouse(&mut app, &m, &hits(vec![t]), click(1, 0), Instant::now());
        tap(Target::SetMove(1, true));
        tap(Target::Row(NodeKey::Agent(8)));
        tap(Target::SetStyle(TenantStyle::Full));
        tap(Target::SetSave);
        assert_eq!(
            app.sel_brigade, before,
            "the board under the dialog takes no click"
        );
        assert_eq!(
            (app.toggles.tenant_style, app.toggles.tenant_order.clone()),
            (TenantStyle::Full, vec!["b".to_string(), "a".into()])
        );
    }

    #[test]
    fn entering_tenants_mode_picks_the_selections_tenant() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(9));
        app.set_levels(&m, Levels::Tenants);
        assert_eq!(
            (app.toggles.strip_pick.as_deref(), app.sel_brigade.clone()),
            (Some("a"), Some(NodeKey::Agent(9)))
        );
    }

    #[test]
    fn n_in_tenants_mode_picks_the_tenant_that_needs_you() {
        let m = model(vec![q(1, 7, QKind::Dialog, None)]);
        let mut app = App::default();
        app.toggles.levels = Levels::Tenants;
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char('n')));
        assert_eq!(
            (app.toggles.strip_pick.as_deref(), app.sel_brigade.clone()),
            (Some("a"), Some(NodeKey::Agent(7)))
        );
    }

    #[test]
    fn f5_asks_confirm_then_y_reloads() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        for tab in TABS {
            app.toggles.tab = tab;
            assert_eq!(on_key(&mut app, &m, key(KeyCode::F(5))), None);
            assert_eq!(app.input, Input::Confirm(Pending::Reload), "{tab:?}");
            assert_eq!(on_key(&mut app, &m, ch('y')), Some(Act::Reload));
        }
        on_key(&mut app, &m, key(KeyCode::F(5)));
        assert_eq!(
            on_key(&mut app, &m, ch('n')),
            None,
            "anything but y cancels"
        );
        assert_eq!(app.status, "canceled");
        // The footer hint is clickable too.
        let h = hits(vec![Target::Reload]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert_eq!(app.input, Input::Confirm(Pending::Reload));
    }

    #[test]
    fn x_asks_confirm_then_y_stops_same_agent() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        assert_eq!(on_key(&mut app, &m, ch('x')), None);
        assert_eq!(
            app.input,
            Input::Confirm(Pending::Stop {
                agent: 8,
                name: "cook8".into()
            })
        );
        app.sel_brigade = Some(NodeKey::Agent(7)); // selection moved meanwhile
        assert_eq!(on_key(&mut app, &m, ch('y')), Some(Act::Stop(8)));
        assert_eq!(app.input, Input::None);
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, ch('x'));
        assert_eq!(
            on_key(&mut app, &m, ch('n')),
            None,
            "anything but y cancels"
        );
        select(&mut app, &m, NodeKey::Agent(5));
        assert_eq!(on_key(&mut app, &m, ch('x')), None);
        assert_eq!(
            app.input,
            Input::None,
            "sous cannot be stopped from the board"
        );
    }

    #[test]
    fn c_compacts_any_agent_with_a_pane_at_once() {
        let m = model(vec![]);
        let mut app = App::default();
        for (key, id) in [
            (NodeKey::Root, 1),
            (NodeKey::Agent(5), 5),
            (NodeKey::Agent(8), 8),
        ] {
            select(&mut app, &m, key);
            assert_eq!(on_key(&mut app, &m, ch('C')), Some(Act::Compact(id)));
        }
        select(&mut app, &m, NodeKey::Agent(9));
        assert_eq!(on_key(&mut app, &m, ch('C')), None, "a commis has no pane");
    }

    #[test]
    fn r_asks_then_restarts_chef_or_sous_only() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        assert_eq!(on_key(&mut app, &m, ch('R')), None);
        assert_eq!(
            app.input,
            Input::Confirm(Pending::Restart {
                agent: 5,
                name: "a".into(),
                chef: false
            })
        );
        assert_eq!(on_key(&mut app, &m, ch('y')), Some(Act::Restart(5)));
        select(&mut app, &m, NodeKey::Root);
        on_key(&mut app, &m, ch('R'));
        assert!(
            matches!(
                app.input,
                Input::Confirm(Pending::Restart {
                    agent: 1,
                    chef: true,
                    ..
                })
            ),
            "{:?}",
            app.input
        );
        assert_eq!(
            on_key(&mut app, &m, ch('n')),
            None,
            "anything but y cancels"
        );
        select(&mut app, &m, NodeKey::Agent(8));
        assert_eq!(on_key(&mut app, &m, ch('R')), None);
        assert_eq!(app.input, Input::None, "a cook is not restarted");
        assert!(app.status.contains("compact"), "{}", app.status);
    }

    #[test]
    fn compact_and_restart_wait_until_the_agent_rests() {
        let mut i_agents = vec![
            agent(1, Role::Chef, None),
            agent(5, Role::Sous, None),
            agent(8, Role::Cook, None),
        ];
        i_agents[1].state = "working".into();
        i_agents[2].state = "blocked".into();
        let i = Inputs {
            agents: i_agents,
            tenants: tenants(&["a"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        let m = build_model(&i, true, None);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        assert_eq!(on_key(&mut app, &m, ch('R')), None);
        assert_eq!(app.input, Input::None);
        assert!(app.status.contains("at work"), "{}", app.status);
        assert_eq!(on_key(&mut app, &m, ch('C')), None);
        select(&mut app, &m, NodeKey::Agent(8));
        assert_eq!(on_key(&mut app, &m, ch('C')), None);
        assert!(app.status.contains("dialog"), "{}", app.status);
    }

    #[test]
    fn a_codex_sous_has_both_buttons() {
        let mut sous = agent(5, Role::Sous, None);
        sous.kind = "codex".into();
        let i = Inputs {
            agents: vec![agent(1, Role::Chef, None), sous],
            tenants: tenants(&["a"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        let m = build_model(&i, true, None);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        let n = app.selected_node(&m).unwrap();
        assert_eq!(session_keys(&n), ['C', 'R']);
        assert_eq!(unsupported_why(&n, 'C'), None);
        assert_eq!(unsupported_why(&n, 'R'), None);
    }

    #[test]
    fn buttons_dim_for_a_plain_agent() {
        // Canvas `Thread` prop `plain`: kitchen cannot type opencode's commands.
        let mut ag = vec![
            agent(1, Role::Chef, None),
            agent(5, Role::Sous, None),
            agent(8, Role::Cook, None),
        ];
        ag[1].kind = "opencode".into();
        ag[2].kind = "opencode".into();
        let i = Inputs {
            agents: ag,
            tenants: tenants(&["a"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        let m = build_model(&i, true, None);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        let n = app.selected_node(&m).unwrap();
        assert_eq!(
            unsupported_why(&n, 'C').as_deref(),
            Some("not supported by opencode")
        );
        assert_eq!(
            unsupported_why(&n, 'R').as_deref(),
            Some("not supported by opencode")
        );
        assert_eq!(on_key(&mut app, &m, ch('C')), None);
        assert!(
            app.status.contains("not supported by opencode"),
            "{}",
            app.status
        );
        assert_eq!(on_key(&mut app, &m, ch('R')), None);
        assert_eq!(
            app.input,
            Input::None,
            "no confirm for a restart it cannot do"
        );
        select(&mut app, &m, NodeKey::Root);
        assert_eq!(
            unsupported_why(&app.selected_node(&m).unwrap(), 'C'),
            None,
            "a Claude chef compacts"
        );
    }

    #[test]
    fn session_buttons_act_as_their_keys() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        let h = hits(vec![Target::Session('C')]);
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), Instant::now()),
            Some(Act::Compact(5))
        );
        let h = hits(vec![Target::Session('R')]);
        on_mouse(
            &mut app,
            &m,
            &h,
            click(1, 0),
            Instant::now() + Duration::from_secs(1),
        );
        assert!(matches!(
            app.input,
            Input::Confirm(Pending::Restart { agent: 5, .. })
        ));
    }

    fn on_pass_tab(m: &Model) -> App {
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(m);
        app
    }

    /// A model refresh as the board's loop takes it.
    fn refresh(app: &mut App, mut m: Model) -> Model {
        app.hold_sent(&mut m);
        app.sync(&m);
        m
    }

    /// An answer on its way: the same question takes no second one, the next question does.
    #[test]
    fn a_sent_question_takes_no_second_answer() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, Some(3)),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = on_pass_tab(&m);
        let act = on_key(&mut app, &m, ch('2')).unwrap();
        assert!(app.mark_sent(&act, &m));
        assert_eq!(app.sent(1).unwrap().what, "2 y");
        assert!(app.sent(1).unwrap().to_agent);
        for k in ['1', '2', 's', 'z', 'i'] {
            assert_eq!(on_key(&mut app, &m, ch(k)), None, "{k}");
        }
        assert_eq!(app.input, Input::None, "no box opens either");
        assert!(!app.mark_sent(&act, &m), "a click behind it is dropped");
        on_key(&mut app, &m, ch('n'));
        let next = on_key(&mut app, &m, ch('1')).unwrap();
        assert!(app.mark_sent(&next, &m));
        // Acts on no question are never held.
        assert!(app.mark_sent(&Act::Focus(7), &m));
        assert!(app.mark_sent(&Act::Focus(7), &m));
    }

    /// The ledger closes an answered question at once; its card stays until the act is over
    /// and a model loaded after that says what became of it.
    #[test]
    fn a_sent_question_stays_until_its_answer_settled() {
        let both = || vec![q(1, 7, QKind::Dialog, None), q(2, 8, QKind::Dialog, None)];
        let ids = |m: &Model| m.pass.iter().map(|r| r.qid).collect::<Vec<_>>();
        let m = model(both());
        let mut app = on_pass_tab(&m);
        let act = on_key(&mut app, &m, ch('1')).unwrap();
        app.mark_sent(&act, &m);

        let claimed = refresh(&mut app, model(vec![q(2, 8, QKind::Dialog, None)]));
        assert_eq!(ids(&claimed), [1, 2], "held in its place");
        assert!(claimed.questions.contains_key(&1));
        assert_eq!(app.sel_pass, Some(1));

        // A model loaded before the act ended is not its outcome yet.
        app.settle_sent(1, m.now + chrono::Duration::seconds(1));
        let old = refresh(&mut app, model(vec![q(2, 8, QKind::Dialog, None)]));
        assert_eq!(ids(&old), [1, 2]);

        // Its next tab's question (#3) is picked, wherever it is in the queue.
        let mut after = model(vec![
            q(2, 8, QKind::Dialog, None),
            q(3, 7, QKind::Dialog, None),
        ]);
        after.now = m.now + chrono::Duration::seconds(2);
        let after = refresh(&mut app, after);
        assert_eq!(ids(&after), [2, 3]);
        assert_eq!(app.sel_pass, Some(3));
        assert!(app.sent(1).is_none());
    }

    /// Not delivered: the question is back on the pass and takes an answer again.
    #[test]
    fn a_failed_answer_brings_the_options_back() {
        let m = model(vec![q(1, 7, QKind::Dialog, None)]);
        let mut app = on_pass_tab(&m);
        let act = on_key(&mut app, &m, ch('1')).unwrap();
        app.mark_sent(&act, &m);
        app.settle_sent(1, m.now);
        let m = refresh(&mut app, model(vec![q(1, 7, QKind::Dialog, None)]));
        assert_eq!(m.pass.len(), 1);
        assert_eq!(on_key(&mut app, &m, ch('1')), Some(act));
    }

    #[test]
    fn pass_digit_answers_selected_qid() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(app.sel_pass, Some(1));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(
            on_key(&mut app, &m, ch('2')),
            Some(Act::Answer {
                qid: 2,
                reply: Reply::Option(2)
            })
        );
        assert_eq!(on_key(&mut app, &m, ch('3')), None, "out of range");
    }

    #[test]
    fn selection_follows_qid_after_reorder() {
        let m1 = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m1);
        on_key(&mut app, &m1, key(KeyCode::Down));
        assert_eq!(app.sel_pass, Some(2));
        let m2 = model(vec![
            q(3, 5, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
            q(1, 7, QKind::Dialog, None),
        ]);
        app.sync(&m2);
        assert_eq!(app.sel_pass, Some(2));
        assert_eq!(
            on_key(&mut app, &m2, ch('1')),
            Some(Act::Answer {
                qid: 2,
                reply: Reply::Option(1)
            })
        );
        let m3 = model(vec![
            q(3, 5, QKind::Dialog, None),
            q(1, 7, QKind::Dialog, None),
        ]);
        app.sync(&m3);
        assert_eq!(app.sel_pass, Some(1), "gone: the row that took its place");
    }

    #[test]
    fn i_opens_text_only_with_type_option() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, Some(3)),
        ]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        on_key(&mut app, &m, ch('i'));
        assert_eq!(app.input, Input::None);
        on_key(&mut app, &m, ch('n'));
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Answer {
                qid: 2,
                text: Editor::new(true)
            }
        );
        for c in "ok go".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Answer {
                qid: 2,
                reply: Reply::Text("ok go".into())
            })
        );
    }

    /// A multi question (canvas `Pass` prop `multi`): digits and clicks toggle on the board
    /// only; ⏎ sends the checked ones; `i` sends a text with them.
    #[test]
    fn a_multi_ask_toggles_on_the_board() {
        let mut mq = q(1, 7, QKind::Ask, Some(3));
        mq.options = vec!["a".into(), "b".into()];
        mq.multi = true;
        let m = model(vec![mq]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(on_key(&mut app, &m, ch('2')), None);
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Many {
                    options: vec![2],
                    text: None
                }
            })
        );
        // A single-choice ask answers on its digit.
        let mut sq = q(2, 7, QKind::Ask, Some(3));
        sq.options = vec!["a".into(), "b".into()];
        let m = model(vec![sq]);
        app.sync(&m);
        assert_eq!(
            on_key(&mut app, &m, ch('2')),
            Some(Act::Answer {
                qid: 2,
                reply: Reply::Option(2)
            })
        );
    }

    #[test]
    fn an_undelivered_ask_offers_resend_the_sous_or_drop() {
        // Canvas `Pass` prop `ask = moved / unknown`: the options are kitchen's, not the agent's.
        let mut aq = q(2, 7, QKind::Ask, Some(3));
        aq.options = vec!["a".into(), "b".into()];
        aq.status = QStatus::DeliveryFailed;
        aq.answer = Some("option 1: a".into());
        let m = model(vec![aq]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(on_key(&mut app, &m, ch('1')), Some(Act::ResendAsk(2)));
        assert_eq!(on_key(&mut app, &m, ch('2')), Some(Act::Delegate(2)));
        assert_eq!(on_key(&mut app, &m, ch('3')), Some(Act::DropAsk(2)));
        assert_eq!(
            on_key(&mut app, &m, ch('i')),
            None,
            "no new answer while one is kept"
        );
        assert_eq!(app.input, Input::None);
    }

    #[test]
    fn a_multi_question_is_checked_on_the_board_then_sent() {
        let mut mq = q(1, 7, QKind::Multi, Some(4));
        mq.options = vec!["a".into(), "b".into(), "c".into()];
        let m = model(vec![mq]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            None,
            "nothing checked yet"
        );
        assert_eq!(on_key(&mut app, &m, ch('3')), None);
        assert_eq!(on_key(&mut app, &m, ch('1')), None);
        assert_eq!(on_key(&mut app, &m, ch('9')), None, "out of range: ignored");
        assert_eq!(app.multi_checked(1), vec![1, 3]);
        on_key(&mut app, &m, ch('3'));
        assert_eq!(app.multi_checked(1), vec![1]);
        on_key(&mut app, &m, ch('2'));
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Many {
                    options: vec![1, 2],
                    text: None
                }
            })
        );
        // A click on an option toggles it, as its digit does.
        let h = hits(vec![Target::PassOption { qid: 1, n: 3 }]);
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), Instant::now()),
            None
        );
        assert_eq!(app.multi_checked(1), vec![1, 2, 3]);
        on_key(&mut app, &m, ch('i'));
        for c in "more".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Many {
                    options: vec![1, 2, 3],
                    text: Some("more".into())
                }
            })
        );
    }

    #[test]
    fn pass_digits_answer_a_check_question() {
        let mut question = q(1, 7, QKind::Check, Some(3));
        question.options = vec![
            "Ask sous a to handle it".into(),
            "Ack: stop paging, keep watching".into(),
        ];
        let m = model(vec![question]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(
            on_key(&mut app, &m, ch('2')),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Option(2)
            })
        );
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Answer {
                qid: 1,
                text: Editor::new(true)
            }
        );
    }

    #[test]
    fn a_proposal_is_answered_on_the_pass_not_delegated() {
        let mut question = q(1, 7, QKind::Proposal, Some(4));
        question.options = vec![
            "Hire a cook".into(),
            "Do it yourself".into(),
            "Not needed".into(),
        ];
        let m = model(vec![question]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(
            on_key(&mut app, &m, ch('1')),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Option(1)
            })
        );
        assert_eq!(
            on_key(&mut app, &m, ch('s')),
            None,
            "the sous asked it: it cannot decide it"
        );
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Answer {
                qid: 1,
                text: Editor::new(true)
            }
        );
    }

    #[test]
    fn raw_has_no_answer_keys() {
        let m = model(vec![q(1, 7, QKind::Raw, None)]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        assert_eq!(on_key(&mut app, &m, ch('1')), None);
        assert_eq!(
            on_key(&mut app, &m, ch('s')),
            None,
            "raw cannot be delegated"
        );
        assert_eq!(on_key(&mut app, &m, ch('o')), Some(Act::Open(1)));
        assert_eq!(on_key(&mut app, &m, ch('z')), Some(Act::Snooze(1)));
    }

    #[test]
    fn plan_digits_toggle_items_enter_approves_checked() {
        let mut m = model(vec![q(4, 5, QKind::Plan, None)]);
        let item = |idx: u32| crate::ledger::PlanItem {
            id: idx as i64,
            idx,
            task_id: format!("T-{idx}"),
            title: None,
            name: "n".into(),
            model: None,
            note: None,
            approved: None,
        };
        m.plan_items.insert(4, vec![item(1), item(2), item(3)]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        on_key(&mut app, &m, ch('2'));
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::PlanApprove {
                qid: 4,
                items: vec![1, 3]
            })
        );
        on_key(&mut app, &m, ch(' ')); // some unchecked → check all
        on_key(&mut app, &m, ch(' ')); // all checked → uncheck all
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            None,
            "nothing checked"
        );
        on_key(&mut app, &m, ch('e'));
        for c in "split".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::PlanReturn {
                qid: 4,
                comment: "split".into()
            })
        );
        on_key(&mut app, &m, ch('x'));
        assert_eq!(
            on_key(&mut app, &m, ch('y')),
            Some(Act::PlanReject { qid: 4 })
        );
    }

    #[test]
    fn tenant_row_start_assign_autonomy() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Tenant("b".into()));
        assert_eq!(
            on_key(&mut app, &m, ch('S')),
            Some(Act::StartSous("b".into()))
        );
        on_key(&mut app, &m, ch('A'));
        for c in "T-5 rotate logs".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Assign {
                tenant: "b".into(),
                task: "T-5".into(),
                note: Some("rotate logs".into())
            })
        );
        // Below the sous (a cook, its commis, the inspector) A assigns to the tenant's sous.
        for k in [
            NodeKey::Agent(7),
            NodeKey::Agent(9),
            NodeKey::Inspector("a".into()),
        ] {
            select(&mut app, &m, k.clone());
            app.input = Input::None;
            on_key(&mut app, &m, ch('A'));
            assert!(
                matches!(&app.input, Input::Assign { tenant, .. } if tenant == "a"),
                "{k:?}: {:?}",
                app.input
            );
        }
        app.input = Input::None;
        select(&mut app, &m, NodeKey::Agent(5));
        assert_eq!(on_key(&mut app, &m, ch('S')), None, "sous already running");
        on_key(&mut app, &m, ch('M'));
        assert_eq!(
            app.input,
            Input::Confirm(Pending::Autonomy {
                tenant: "a".into(),
                mode: Autonomy::Plan
            })
        );
        assert_eq!(
            on_key(&mut app, &m, ch('y')),
            Some(Act::Autonomy {
                tenant: "a".into(),
                mode: Autonomy::Plan
            })
        );
    }

    #[test]
    fn russian_keys_assign_and_message_without_changing_the_text() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(5));
        for (c, mods) in [
            ('Ф', KeyModifiers::NONE),
            ('Ф', KeyModifiers::SHIFT),
            ('ф', KeyModifiers::SHIFT),
        ] {
            on_key(&mut app, &m, KeyEvent::new(KeyCode::Char(c), mods));
            for c in "Т-5 проверить ёжика".chars() {
                on_key(&mut app, &m, ch(c));
            }
            assert_eq!(
                on_key(&mut app, &m, key(KeyCode::Enter)),
                Some(Act::Assign {
                    tenant: "a".into(),
                    task: "Т-5".into(),
                    note: Some("проверить ёжика".into())
                })
            );
        }
        on_key(&mut app, &m, ch('ш'));
        for c in "Файл готов?".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Message {
                agent: 5,
                text: "Файл готов?".into()
            })
        );
    }

    #[test]
    fn russian_keys_respect_modes_and_modifiers() {
        let m = model(vec![]);
        let mut app = App::default();
        for mods in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            let modified_q = KeyEvent::new(KeyCode::Char('й'), mods);
            assert_eq!(on_key(&mut app, &m, modified_q), None);
        }
        on_key(&mut app, &m, ch('б')); // comma opens settings
        on_key(&mut app, &m, ch('о')); // j moves from style to columns
        assert!(matches!(
            app.settings.as_ref().map(|s| s.at),
            Some(SetAt::Col(_))
        ));
        on_key(&mut app, &m, key(KeyCode::Esc));
        on_key(&mut app, &m, key(KeyCode::F(5)));
        assert_eq!(on_key(&mut app, &m, ch('н')), Some(Act::Reload));
        on_key(&mut app, &m, ch('/'));
        for k in [ch('Ш'), ch('ф')] {
            assert_eq!(on_key(&mut app, &m, k), None);
        }
        assert_eq!(app.filter, "Шф");
    }

    #[test]
    fn quit_from_anywhere_but_input() {
        let m = model(vec![]);
        let mut app = App::default();
        assert_eq!(on_key(&mut app, &m, ch('q')), Some(Act::Quit));
        on_key(&mut app, &m, ch('/'));
        assert_eq!(on_key(&mut app, &m, ch('q')), None, "typed into the filter");
        assert_eq!(app.input, Input::Filter("q".into()));
        assert_eq!(
            on_key(
                &mut app,
                &m,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Some(Act::Quit)
        );
    }

    #[test]
    fn toggles_cycle_l_v_c_and_tabs() {
        let m = model(vec![]);
        let mut app = App::default();
        on_key(&mut app, &m, ch('l'));
        on_key(&mut app, &m, ch('v'));
        on_key(&mut app, &m, ch('c'));
        assert_eq!(
            (app.toggles.levels, app.toggles.view, app.toggles.style),
            (Levels::One, View::Cards, Style::A)
        );
        on_key(&mut app, &m, key(KeyCode::Tab));
        assert_eq!(app.toggles.tab, Tab::Pass);
        on_key(&mut app, &m, ch('3'));
        assert_eq!(
            app.toggles.tab,
            Tab::Pass,
            "digits answer on the pass, never switch tabs there"
        );
        on_key(&mut app, &m, key(KeyCode::Tab));
        assert_eq!(app.toggles.tab, Tab::Orders);
        on_key(&mut app, &m, ch('4'));
        assert_eq!(app.toggles.tab, Tab::History);
        on_key(&mut app, &m, key(KeyCode::BackTab));
        assert_eq!(app.toggles.tab, Tab::Orders);
        on_key(&mut app, &m, ch('1'));
        assert_eq!(app.toggles.tab, Tab::Brigade);
    }

    #[test]
    fn a_jumps_to_the_agents_question() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, ch('a'));
        assert_eq!((app.toggles.tab, app.sel_pass), (Tab::Pass, Some(2)));
    }

    // ----- mouse and help -----

    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;
    use std::time::{Duration, Instant};

    fn click(x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn wheel(down: bool) -> MouseEvent {
        let kind = if down {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        };
        MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// One target per row: y = 0, 1, 2, ...
    fn hits(ts: Vec<Target>) -> Hits {
        let mut h = Hits::default();
        for (y, t) in ts.into_iter().enumerate() {
            h.add(
                Rect {
                    x: 0,
                    y: y as u16,
                    width: 20,
                    height: 1,
                },
                t,
            );
        }
        h
    }

    #[test]
    fn later_hit_wins_and_misses_are_none() {
        let mut h = Hits::default();
        h.add(
            Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 5,
            },
            Target::Row(NodeKey::Agent(5)),
        );
        h.add(
            Rect {
                x: 2,
                y: 2,
                width: 3,
                height: 1,
            },
            Target::Row(NodeKey::Agent(7)),
        );
        assert_eq!(h.at(3, 2), Some(&Target::Row(NodeKey::Agent(7))));
        assert_eq!(h.at(0, 0), Some(&Target::Row(NodeKey::Agent(5))));
        assert_eq!(h.at(30, 0), None);
    }

    #[test]
    fn click_tab_switches_and_click_row_selects() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![
            Target::Tab(Tab::History),
            Target::Row(NodeKey::Agent(8)),
        ]);
        let t = Instant::now();
        assert_eq!(on_mouse(&mut app, &m, &h, click(1, 0), t), None);
        assert_eq!(app.toggles.tab, Tab::History);
        app.toggles.tab = Tab::Brigade;
        assert_eq!(on_mouse(&mut app, &m, &h, click(1, 1), t), None);
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(8)));
    }

    #[test]
    fn a_click_on_the_write_box_opens_it_like_i() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::WriteBox]);
        let mut by_key = app.clone();
        on_key(&mut by_key, &m, ch('i'));
        assert_ne!(
            by_key.input,
            Input::None,
            "the selected row takes a message"
        );
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), Instant::now()),
            None
        );
        assert_eq!(app.input, by_key.input);
    }

    #[test]
    fn double_click_row_acts_like_enter_but_slow_clicks_do_not() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::Row(NodeKey::Agent(8))]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert_eq!(
            on_mouse(
                &mut app,
                &m,
                &h,
                click(1, 0),
                t + Duration::from_millis(200)
            ),
            Some(Act::Focus(8))
        );
        let t2 = t + Duration::from_secs(5);
        on_mouse(&mut app, &m, &h, click(1, 0), t2);
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), t2 + Duration::from_secs(1)),
            None,
            "too slow"
        );
    }

    #[test]
    fn double_click_on_a_turn_copies_its_text_and_the_wheel_still_scrolls() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::Turn("> Dear Tetiana,\n> hi".into())]);
        let t = Instant::now();
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), t),
            None,
            "one click copies nothing"
        );
        assert_eq!(
            on_mouse(
                &mut app,
                &m,
                &h,
                click(1, 0),
                t + Duration::from_millis(200)
            ),
            Some(Act::Copy("> Dear Tetiana,\n> hi".into()))
        );
        app.thread_max.set(Some(50));
        on_mouse(
            &mut app,
            &m,
            &h,
            MouseEvent {
                column: 1,
                ..wheel(false)
            },
            t,
        );
        assert_eq!(
            app.thread_scroll, THREAD_WHEEL,
            "the wheel over a turn scrolls the thread"
        );
    }

    #[test]
    fn click_option_answers_that_question_and_side_pass_click_opens_the_pass() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![
            Target::PassRow(2),
            Target::PassOption { qid: 2, n: 2 },
            Target::PassOption { qid: 2, n: 3 },
        ]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert_eq!((app.toggles.tab, app.sel_pass), (Tab::Pass, Some(2)));
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 1), t),
            Some(Act::Answer {
                qid: 2,
                reply: Reply::Option(2)
            })
        );
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 2), t),
            None,
            "no such option"
        );
    }

    #[test]
    fn the_pass_buttons_act_as_their_keys() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        app.sel_pass = Some(2);
        let h = hits(vec![Target::PassKey('o'), Target::PassKey('z')]);
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), Instant::now()),
            Some(Act::Open(2))
        );
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 1), Instant::now()),
            Some(Act::Snooze(2))
        );
    }

    #[test]
    fn double_click_on_a_pass_row_opens_the_askers_pane() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::PassRow(2)]);
        let t = Instant::now();
        assert_eq!(
            on_mouse(&mut app, &m, &h, click(1, 0), t),
            None,
            "one click selects"
        );
        assert_eq!(
            on_mouse(
                &mut app,
                &m,
                &h,
                click(1, 0),
                t + Duration::from_millis(200)
            ),
            Some(Act::Open(2))
        );
        assert_eq!(app.sel_pass, Some(2));
    }

    #[test]
    fn click_plan_item_toggles_it() {
        let mut m = model(vec![q(4, 5, QKind::Plan, None)]);
        let item = |idx: u32| crate::ledger::PlanItem {
            id: idx as i64,
            idx,
            task_id: format!("T-{idx}"),
            title: None,
            name: "n".into(),
            model: None,
            note: None,
            approved: None,
        };
        m.plan_items.insert(4, vec![item(1), item(2)]);
        let mut app = App {
            toggles: Toggles {
                tab: Tab::Pass,
                ..Default::default()
            },
            ..Default::default()
        };
        app.sync(&m);
        let h = hits(vec![Target::PlanItem { qid: 4, idx: 1 }]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert_eq!(app.checked_items(&m, 4), vec![2]);
    }

    #[test]
    fn wheel_moves_the_selection_but_not_in_the_brigade() {
        let m = model(vec![
            q(1, 7, QKind::Dialog, None),
            q(2, 8, QKind::Dialog, None),
        ]);
        let mut app = App::default();
        app.sync(&m);
        let h = Hits::default();
        let sel = app.sel_brigade.clone();
        on_mouse(&mut app, &m, &h, wheel(true), Instant::now());
        assert_eq!(app.sel_brigade, sel, "the brigade only scrolls");
        app.toggles.tab = Tab::Pass;
        on_mouse(&mut app, &m, &h, wheel(true), Instant::now());
        assert_eq!(app.sel_pass, Some(2));
        on_mouse(&mut app, &m, &h, wheel(false), Instant::now());
        assert_eq!(app.sel_pass, Some(1));
    }

    #[test]
    fn click_segments_switch_levels_view_and_style() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        app.drill = vec![NodeKey::Agent(5)];
        let h = hits(vec![
            Target::Levels(Levels::One),
            Target::View(View::Cards),
            Target::Style(Style::A),
        ]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert_eq!(app.toggles.levels, Levels::One);
        assert!(app.drill.is_empty(), "switching levels starts at the top");
        on_mouse(&mut app, &m, &h, click(1, 1), t);
        on_mouse(&mut app, &m, &h, click(1, 2), t);
        assert_eq!(
            (app.toggles.view, app.toggles.style),
            (View::Cards, Style::A)
        );
    }

    #[test]
    fn settings_show_and_hide_the_columns_on_save() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char(',')));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Col(Col::Progress),
            "down from the style: the columns"
        );
        for _ in 0..6 {
            on_key(&mut app, &m, key(KeyCode::Right));
        }
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Col(Col::Tok),
            "→ stops at the last column"
        );
        on_key(&mut app, &m, key(KeyCode::Char(' ')));
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(app.settings.as_ref().unwrap().at, SetAt::Col(Col::Cost));
        assert!(!app.settings.as_ref().unwrap().cols.shows(Col::Tok));
        assert!(
            app.toggles.cols.shows(Col::Tok),
            "nothing applies before saving"
        );
        // A click flips a column and puts the cursor on it.
        let t = Instant::now();
        on_mouse(
            &mut app,
            &m,
            &hits(vec![Target::SetCol(Col::Ctx)]),
            click(1, 0),
            t,
        );
        assert_eq!(app.settings.as_ref().unwrap().at, SetAt::Col(Col::Ctx));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(
            app.settings.as_ref().unwrap().at,
            SetAt::Order(0),
            "down from the columns: the tenants"
        );
        on_key(&mut app, &m, key(KeyCode::Enter));
        let c = app.toggles.cols;
        assert!(
            !c.shows(Col::Tok)
                && !c.shows(Col::Ctx)
                && c.shows(Col::Cost)
                && c.shows(Col::Progress),
            "{c:?}"
        );
        // Esc drops a change.
        on_key(&mut app, &m, key(KeyCode::Char(',')));
        on_key(&mut app, &m, key(KeyCode::Down));
        on_key(&mut app, &m, key(KeyCode::Char(' ')));
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.toggles.cols.shows(Col::Progress));
    }

    // ----- tenant groups -----

    /// `model` with tenant `a` in group `x`, `b` without a group, and with `c` (group `y`, no
    /// sous) when asked; the chef belongs to no tenant.
    fn grouped(questions: Vec<Question>, with_c: bool) -> Model {
        let mut chef = agent(1, Role::Chef, None);
        chef.tenant = None;
        let mut ts = tenants(if with_c {
            &["a", "b", "c"]
        } else {
            &["a", "b"]
        });
        ts[0].group = Some("x".into());
        if with_c {
            ts[2].group = Some("y".into());
        }
        let i = Inputs {
            agents: vec![
                chef,
                agent(5, Role::Sous, None),
                agent(7, Role::Cook, None),
                agent(8, Role::Cook, None),
            ],
            commis: vec![agent(9, Role::Commis, Some(7))],
            human: questions,
            tenants: ts,
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        build_model(&i, true, None)
    }

    fn keys_of(app: &App, m: &Model) -> Vec<NodeKey> {
        visible(app, m).iter().map(|r| r.node.key.clone()).collect()
    }

    #[test]
    fn an_off_group_leaves_the_brigade() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.sync(&m);
        let all = keys_of(&app, &m);
        app.toggle_group(&m, "x");
        let shown = shown_tree(&app, &m).unwrap();
        assert!(
            shown
                .children
                .iter()
                .all(|c| c.tenant.as_deref() != Some("a")),
            "{:?}",
            shown.children
        );
        let keys = keys_of(&app, &m);
        for id in [5, 7, 8, 9] {
            assert!(
                !keys.contains(&NodeKey::Agent(id)),
                "agent {id} still shown: {keys:?}"
            );
        }
        assert_eq!(keys, vec![NodeKey::Root, NodeKey::Tenant("b".into())]);
        app.toggle_group(&m, "x");
        assert_eq!(keys_of(&app, &m), all);
    }

    #[test]
    fn hiding_the_selected_agent_selects_the_chef() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(7));
        app.toggle_group(&m, "x");
        assert_eq!(app.sel_brigade, Some(NodeKey::Root));
        app.sync(&m);
        assert_eq!(app.sel_brigade, Some(NodeKey::Root), "after a refresh too");
    }

    #[test]
    fn one_level_hiding_selects_the_first_shown_row() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        select(&mut app, &m, NodeKey::Agent(7));
        app.toggle_group(&m, "x");
        assert!(app.drill.is_empty());
        // The top level's first row is its head, the chef.
        assert_eq!(app.sel_brigade, Some(NodeKey::Root));
        app.sync(&m);
        assert_eq!(app.sel_brigade, Some(NodeKey::Root), "after a refresh too");
    }

    #[test]
    fn one_level_top_lists_chef_then_tenants() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.sync(&m);
        let rows = visible(&app, &m);
        assert_eq!(rows[0].node.key, NodeKey::Root);
        assert!(rows[0].head && rows[0].depth == 0);
        let rest: Vec<(NodeKey, usize, bool)> = rows[1..]
            .iter()
            .map(|r| (r.node.key.clone(), r.depth, r.summary))
            .collect();
        assert_eq!(
            rest,
            vec![
                (NodeKey::Agent(5), 1, true),
                (NodeKey::Tenant("b".into()), 1, true)
            ]
        );
        assert!(rows[1..].iter().all(|r| !r.head));
    }

    #[test]
    fn enter_on_head_goes_up_and_selects_where_we_came_from() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        select(&mut app, &m, NodeKey::Agent(5));
        let rows = visible(&app, &m);
        assert!(
            rows[0].head && rows[0].summary && rows[0].node.key == NodeKey::Agent(5),
            "the tenant heads its level"
        );
        assert_eq!(on_key(&mut app, &m, key(KeyCode::Enter)), None);
        assert!(app.drill.is_empty());
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
    }

    #[test]
    fn enter_on_top_head_focuses_the_chef() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        select(&mut app, &m, NodeKey::Root);
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Focus(1))
        );
        assert!(app.drill.is_empty(), "the top level has nothing above it");
    }

    #[test]
    fn double_click_on_head_goes_up() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        app.sync(&m);
        let h = hits(vec![Target::Row(NodeKey::Agent(5))]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert_eq!(app.drill, vec![NodeKey::Agent(5)], "one click only selects");
        on_mouse(
            &mut app,
            &m,
            &h,
            click(1, 0),
            t + Duration::from_millis(200),
        );
        assert!(app.drill.is_empty());
    }

    #[test]
    fn right_on_head_does_nothing_and_drilling_selects_the_first_child() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        select(&mut app, &m, NodeKey::Agent(5));
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Agent(7)),
            "the first child, not the head"
        );
        select(&mut app, &m, NodeKey::Agent(5));
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(app.drill, vec![NodeKey::Agent(5)], "→ on the head stays");
    }

    /// Tenant a: sous 5, cook 7 asks (commis 9), cook 8 idle. Tenant b: no sous, cook 12 at
    /// work.
    fn focus_model() -> Model {
        let mut chef = agent(1, Role::Chef, None);
        chef.tenant = None;
        let mut c12 = agent(12, Role::Cook, None);
        c12.tenant = Some("b".into());
        c12.state = "working".into();
        let mut ts = tenants(&["a", "b"]);
        ts[0].group = Some("x".into());
        let i = Inputs {
            agents: vec![
                chef,
                agent(5, Role::Sous, None),
                agent(7, Role::Cook, None),
                agent(8, Role::Cook, None),
                c12,
            ],
            commis: vec![agent(9, Role::Commis, Some(7))],
            human: vec![q(1, 7, QKind::Dialog, None)],
            tenants: ts,
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        build_model(&i, true, None)
    }

    /// Tenant a: cook 7 rests but its commis 9 works, 8 and 10 rest, 11 works, 13 asks;
    /// tenant b has no sous and no cooks. `idle`: a cook that rests instead.
    fn block_model(idle: &[i64]) -> Model {
        let mut agents = vec![agent(1, Role::Chef, None), agent(5, Role::Sous, None)];
        agents[0].tenant = None;
        agents.extend([7, 8, 10, 11, 13].map(|id| agent(id, Role::Cook, None)));
        for a in &mut agents {
            if a.id == 11 && !idle.contains(&11) {
                a.state = "working".into();
            }
        }
        let human = if idle.contains(&13) {
            vec![]
        } else {
            vec![q(1, 13, QKind::Dialog, None)]
        };
        let i = Inputs {
            agents,
            commis: vec![agent(9, Role::Commis, Some(7))],
            human,
            tenants: tenants(&["a", "b"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        build_model(&i, true, None)
    }

    fn rest(t: &str) -> NodeKey {
        NodeKey::Rest(t.into())
    }

    #[test]
    fn a_tenant_block_orders_its_cooks_by_state_and_folds_the_calm() {
        use NodeKey::Agent as A;
        let m = block_model(&[]);
        let mut app = App::default();
        app.sync(&m);
        let b = NodeKey::Tenant("b".into());
        assert_eq!(
            keys_of(&app, &m),
            vec![
                NodeKey::Root,
                A(5),
                A(13),
                A(7),
                A(9),
                A(11),
                rest("a"),
                b.clone()
            ],
            "asks, works (7 by its commis), at rest; no calm inspector row"
        );
        let rows = visible(&app, &m);
        assert!(!rows[6].open && rows[6].has_children);
        assert_eq!(
            rows[6]
                .rest
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>(),
            ["cook8", "cook10"]
        );
        assert!(rows[1].gap && rows[7].gap, "a gap around the open block");
        assert!(rows.iter().filter(|r| r.gap).count() == 2);
        assert_eq!(rows[0].rail, None);
        assert!(rows[1..7].iter().all(|r| r.rail.as_deref() == Some("a")));
        // Folded, both tenants are one row each and stand together.
        app.collapsed.insert(A(5));
        let rows = visible(&app, &m);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| !r.gap));
        // The cards and one level keep every cook, in hire order.
        app.collapsed.clear();
        app.toggles.view = View::Cards;
        assert!(keys_of(&app, &m).contains(&A(8)));
        assert!(!keys_of(&app, &m).contains(&rest("a")));
    }

    #[test]
    fn the_rest_row_opens_and_folds_by_keys_and_a_click() {
        use NodeKey::Agent as A;
        let m = block_model(&[]);
        let mut app = App::default();
        select(&mut app, &m, rest("a"));
        assert_eq!(enter_hint(&app, &m), "unfold");
        assert_eq!(on_key(&mut app, &m, key(KeyCode::Enter)), None);
        let at = |app: &App, k: &NodeKey| keys_of(app, &m).iter().position(|x| x == k);
        let r = at(&app, &rest("a")).unwrap();
        assert_eq!(at(&app, &A(8)), Some(r + 1));
        assert_eq!(at(&app, &A(10)), Some(r + 2));
        assert_eq!(enter_hint(&app, &m), "fold");
        // A cook picked inside stays there; ← goes to the rest row, ← again folds it.
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.sel_brigade, Some(A(8)));
        assert_eq!(at(&app, &A(8)), Some(r + 1));
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(app.sel_brigade, Some(rest("a")));
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(at(&app, &A(8)), None);
        on_key(&mut app, &m, key(KeyCode::Right));
        assert!(at(&app, &A(8)).is_some());
        on_key(&mut app, &m, ch('e'));
        assert_eq!(at(&app, &A(8)), None);
        let h = hits(vec![Target::Row(rest("a"))]);
        let t0 = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t0);
        assert!(at(&app, &A(8)).is_some(), "one click opens it");
        on_mouse(
            &mut app,
            &m,
            &h,
            click(1, 0),
            t0 + Duration::from_millis(100),
        );
        assert!(
            at(&app, &A(8)).is_some(),
            "the second of a double click is no toggle"
        );
    }

    #[test]
    fn the_selected_cook_is_not_folded_away_when_it_comes_to_rest() {
        use NodeKey::Agent as A;
        let mut app = App::default();
        let m = block_model(&[]);
        select(&mut app, &m, A(11));
        let m = block_model(&[11]);
        app.sync(&m);
        assert_eq!(app.sel_brigade, Some(A(11)), "its thread stays open");
        let keys = keys_of(&app, &m);
        let i = keys.iter().position(|k| *k == A(11)).unwrap();
        assert_eq!(keys[i + 1], rest("a"));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.sel_brigade, Some(rest("a")));
        assert!(!keys_of(&app, &m).contains(&A(11)), "folded once left");
    }

    #[test]
    fn one_calm_cook_is_a_row_and_a_filter_unfolds_them() {
        let m = model(vec![q(1, 7, QKind::Dialog, None)]);
        let mut app = App::default();
        app.sync(&m);
        assert!(keys_of(&app, &m).contains(&NodeKey::Agent(8)));
        assert!(!keys_of(&app, &m).contains(&rest("a")));
        let m = block_model(&[]);
        app.filter = "cook".into();
        let keys = keys_of(&app, &m);
        assert!(keys.contains(&NodeKey::Agent(8)) && keys.contains(&NodeKey::Agent(10)));
        assert!(!keys.contains(&rest("a")));
    }

    #[test]
    fn a_click_on_a_headers_checks_opens_the_inspector_there() {
        let m = block_model(&[]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::Checks("a".into())]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert_eq!(app.toggles.tab, Tab::Inspector);
        assert_eq!(app.sel_insp_tenant.as_deref(), Some("a"));
    }

    /// `focus_model` with cook 12 (tenant b) asking too.
    fn two_asking() -> Model {
        let mut chef = agent(1, Role::Chef, None);
        chef.tenant = None;
        let mut c12 = agent(12, Role::Cook, None);
        c12.tenant = Some("b".into());
        let i = Inputs {
            agents: vec![
                chef,
                agent(5, Role::Sous, None),
                agent(7, Role::Cook, None),
                agent(8, Role::Cook, None),
                c12,
            ],
            commis: vec![agent(9, Role::Commis, Some(7))],
            human: vec![q(1, 7, QKind::Dialog, None), q(2, 12, QKind::Dialog, None)],
            tenants: tenants(&["a", "b"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        build_model(&i, true, None)
    }

    #[test]
    fn n_cycles_through_needs_rows_in_tree_order() {
        let m = two_asking();
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(7)));
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(12)));
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(7)), "wraps around");
        on_key(&mut app, &m, ch('N'));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Agent(12)),
            "N goes back, wrapping"
        );
    }

    #[test]
    fn n_unfolds_and_drills_to_the_row() {
        let m = two_asking();
        let mut app = App::default();
        app.collapsed.insert(NodeKey::Agent(5));
        app.sync(&m);
        on_key(&mut app, &m, ch('n'));
        assert!(!app.collapsed.contains(&NodeKey::Agent(5)));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(7)));
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.sync(&m);
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.drill, vec![NodeKey::Agent(5)]);
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(7)));
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.drill, vec![NodeKey::Tenant("b".into())]);
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(12)));
    }

    #[test]
    fn n_with_nothing_says_so() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let before = app.sel_brigade.clone();
        on_key(&mut app, &m, ch('n'));
        assert_eq!(app.status, "nothing needs you");
        assert_eq!(app.sel_brigade, before);
    }

    #[test]
    fn f_toggles_focus_and_persists_in_toggles() {
        let m = focus_model();
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, ch('F'));
        assert!(app.toggles.focus);
        let back: Toggles = toml::from_str(&toml::to_string(&app.toggles).unwrap()).unwrap();
        assert!(back.focus);
        on_key(&mut app, &m, ch('F'));
        assert!(!app.toggles.focus);
        let h = hits(vec![Target::Focus(true)]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert!(app.toggles.focus, "the segment turns it on");
    }

    #[test]
    fn focus_keeps_needs_rows_ancestors_and_tenants() {
        let m = focus_model();
        let mut app = App::default();
        app.toggles.focus = true;
        app.sync(&m);
        let rows = visible(&app, &m);
        let keys: Vec<NodeKey> = rows.iter().map(|r| r.node.key.clone()).collect();
        assert_eq!(
            keys,
            vec![
                NodeKey::Root,
                NodeKey::Agent(5),
                NodeKey::Agent(7),
                NodeKey::Tenant("b".into())
            ]
        );
        let a = &rows[1];
        assert!(
            a.open && a.summary,
            "a tenant that needs you is open, with its summary"
        );
        let b = &rows[3];
        assert!(
            !b.open && b.has_children && b.summary,
            "a calm tenant is folded to its summary"
        );
        app.toggles.focus = false;
        assert!(
            !visible(&app, &m)[1].summary,
            "an open tenant keeps its title out of focus"
        );
    }

    #[test]
    fn focus_applies_after_groups_and_filter() {
        let m = focus_model();
        let mut app = App::default();
        app.toggles.focus = true;
        app.toggles.hidden_groups = vec!["x".into()];
        app.sync(&m);
        assert_eq!(
            keys_of(&app, &m),
            vec![NodeKey::Root, NodeKey::Tenant("b".into())]
        );
        app.toggles.hidden_groups.clear();
        app.filter = "zzz".into();
        assert!(keys_of(&app, &m).is_empty());
    }

    #[test]
    fn a_text_filter_keeps_the_drill() {
        let m = grouped(vec![], true);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        app.filter = "b".into();
        app.sync(&m);
        app.toggle_group(&m, "y");
        assert_eq!(app.drill, vec![NodeKey::Agent(5)]);
    }

    #[test]
    fn g_then_a_digit_toggles_a_group() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, ch('g'));
        on_key(&mut app, &m, ch('1'));
        assert_eq!(
            (app.toggles.hidden_groups.clone(), app.toggles.tab),
            (vec!["x".to_string()], Tab::Brigade)
        );
        on_key(&mut app, &m, ch('g'));
        on_key(&mut app, &m, ch('0'));
        assert!(app.toggles.hidden_groups.is_empty(), "g0 shows every group");
        on_key(&mut app, &m, ch('g'));
        on_key(&mut app, &m, ch('9'));
        assert!(app.toggles.hidden_groups.is_empty(), "no 9th group");
        select(&mut app, &m, NodeKey::Agent(7));
        on_key(&mut app, &m, ch('g'));
        on_key(&mut app, &m, ch('e'));
        assert!(!app.pending_g);
        assert!(
            app.collapsed.contains(&NodeKey::Agent(7)),
            "e after g folds as usual"
        );
        on_key(&mut app, &m, ch('2'));
        assert_eq!(app.toggles.tab, Tab::Pass, "a digit alone switches tabs");
    }

    #[test]
    fn a_click_cancels_g() {
        let m = grouped(vec![q(1, 7, QKind::Dialog, None)], false);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, ch('g'));
        on_mouse(
            &mut app,
            &m,
            &hits(vec![Target::Tab(Tab::Pass)]),
            click(1, 0),
            Instant::now(),
        );
        assert!(!app.pending_g);
        app.sync(&m);
        assert_eq!(
            on_key(&mut app, &m, ch('1')),
            Some(Act::Answer {
                qid: 1,
                reply: Reply::Option(1)
            })
        );
    }

    #[test]
    fn a_group_segment_click_toggles() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::Group("x".into())]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert_eq!(app.toggles.hidden_groups, vec!["x".to_string()]);
        on_mouse(&mut app, &m, &h, click(1, 0), t + Duration::from_secs(1));
        assert!(app.toggles.hidden_groups.is_empty());
    }

    #[test]
    fn a_stale_drill_parent_survives_a_group_toggle() {
        // A restarted sous leaves its old id in the drill path; only the open node counts.
        let m = grouped(vec![], true);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(99), NodeKey::Agent(7)];
        app.sync(&m);
        app.toggle_group(&m, "y");
        assert_eq!(app.drill, vec![NodeKey::Agent(99), NodeKey::Agent(7)]);
    }

    #[test]
    fn hiding_rows_above_moves_the_remembered_index() {
        let m = grouped(vec![], true);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Tenant("c".into()));
        app.toggle_group(&m, "x");
        let at = keys_of(&app, &m)
            .iter()
            .position(|k| *k == NodeKey::Tenant("c".into()));
        assert_eq!(Some(app.last_brigade_idx), at);
    }

    #[test]
    fn ctrl_g_is_not_g_and_g_says_it_waits() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.sync(&m);
        on_key(
            &mut app,
            &m,
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
        );
        assert!(!app.pending_g);
        on_key(&mut app, &m, ch('g'));
        assert!(app.status.contains("1-9"), "{}", app.status);
        on_key(
            &mut app,
            &m,
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::ALT),
        );
        assert!(
            app.toggles.hidden_groups.is_empty(),
            "alt+1 is not a group digit"
        );
        assert!(app.status.is_empty(), "the hint goes with the next key");
    }

    #[test]
    fn an_unknown_hidden_group_is_ignored() {
        let m = grouped(vec![], false);
        let mut app = App::default();
        app.sync(&m);
        let all = keys_of(&app, &m);
        app.toggles.hidden_groups = vec!["gone".into()];
        assert_eq!(keys_of(&app, &m), all);
    }

    #[test]
    fn click_mode_segment_switches_the_inspector() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.tab = Tab::Inspector;
        app.sync(&m);
        let h = hits(vec![Target::InspTree(true), Target::InspTree(false)]);
        let t = Instant::now();
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert!(app.toggles.insp_tree);
        on_mouse(&mut app, &m, &h, click(1, 0), t);
        assert!(app.toggles.insp_tree, "the lit segment stays");
        on_mouse(&mut app, &m, &h, click(1, 1), t);
        assert!(!app.toggles.insp_tree);
    }

    #[test]
    fn a_click_outside_the_open_box_closes_it_and_does_its_own_thing() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let h = hits(vec![Target::OpenBox, Target::Tab(Tab::History)]);
        let text = Editor::with_text(true, "half a thought");
        app.input = Input::Message { agent: 1, text };
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert!(app.takes_text(), "a click in the box leaves it open");
        on_mouse(&mut app, &m, &h, click(1, 1), Instant::now());
        assert_eq!(app.input, Input::None);
        assert_eq!(
            app.toggles.tab,
            Tab::History,
            "the same click opens the tab"
        );
        let draft = app.drafts.get(&DraftKey::Message(1)).unwrap();
        assert_eq!(draft.text(), "half a thought", "kept as Esc keeps it");

        // A click on nothing closes it too; the filter keeps filtering, as after ⏎.
        app.input = Input::Filter("x".into());
        app.filter = "x".into();
        on_mouse(&mut app, &m, &h, click(1, 30), Instant::now());
        assert_eq!((&app.input, app.filter.as_str()), (&Input::None, "x"));

        // A question `y / n` still waits for its key.
        app.input = Input::Confirm(Pending::Reload);
        on_mouse(&mut app, &m, &h, click(1, 1), Instant::now());
        assert_eq!(app.input, Input::Confirm(Pending::Reload));
    }

    #[test]
    fn the_wheel_scrolls_the_thread_while_a_box_is_open() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        let text = Editor::with_text(true, "one\ntwo");
        app.input = Input::Message { agent: 1, text };
        let before = app.input.clone();
        let wheel = |row| MouseEvent {
            kind: MouseEventKind::ScrollUp,
            ..click(1, row)
        };
        let h = hits(vec![Target::ThreadText]);
        on_mouse(&mut app, &m, &h, wheel(0), Instant::now());
        assert!(app.thread_scroll > 0);
        // Elsewhere it would act as an arrow key, which is the box's.
        app.toggles.tab = Tab::Pass;
        on_mouse(&mut app, &m, &h, wheel(30), Instant::now());
        assert_eq!(app.input, before);
    }

    #[test]
    fn f1_opens_help_and_the_next_key_or_click_only_closes_it() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        assert_eq!(on_key(&mut app, &m, key(KeyCode::F(1))), None);
        assert!(app.help);
        assert_eq!(
            on_key(&mut app, &m, ch('q')),
            None,
            "q closes help, does not quit"
        );
        assert!(!app.help);
        let h = hits(vec![Target::Help, Target::Tab(Tab::History)]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert!(app.help, "the F1 hint in the footer opens help");
        on_mouse(&mut app, &m, &h, click(1, 1), Instant::now());
        assert!(!app.help);
        assert_eq!(app.toggles.tab, Tab::Brigade, "the click only closed help");
    }

    // ----- arrows and esc -----

    #[test]
    fn left_folds_then_goes_to_parent_right_unfolds_then_goes_to_first_child() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(7));
        on_key(&mut app, &m, key(KeyCode::Left));
        assert!(
            app.collapsed.contains(&NodeKey::Agent(7)),
            "an open node folds first"
        );
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Agent(5)),
            "a folded node goes to its parent"
        );
        select(&mut app, &m, NodeKey::Agent(7));
        on_key(&mut app, &m, key(KeyCode::Right));
        assert!(
            !app.collapsed.contains(&NodeKey::Agent(7)),
            "a folded node unfolds first"
        );
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Agent(9)),
            "an open node goes to its first child"
        );
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(9)), "a leaf stays");
    }

    #[test]
    fn one_level_right_drills_left_goes_up_in_the_table() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        select(&mut app, &m, NodeKey::Agent(5));
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(app.drill, vec![NodeKey::Agent(5)]);
        on_key(&mut app, &m, key(KeyCode::Left));
        assert!(app.drill.is_empty());
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
    }

    #[test]
    fn cards_left_right_move_between_cards_and_up_down_by_grid_rows() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.view = View::Cards;
        // All levels: left / right step between the tenant cards.
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, key(KeyCode::Right));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Tenant("b".into())),
            "next card"
        );
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)), "previous card");
        // One level: a grid; up / down jump a whole grid row.
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        app.grid_cols.set(2);
        select(&mut app, &m, NodeKey::Agent(7));
        on_key(&mut app, &m, key(KeyCode::Down));
        let below = visible(&app, &m)[2].node.key.clone();
        assert_eq!(
            app.sel_brigade,
            Some(below),
            "two cards per row: down skips one"
        );
        on_key(&mut app, &m, key(KeyCode::Left));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(8)));
    }

    #[test]
    fn cards_up_down_move_between_cards_by_grid_rows_and_up_from_the_top_reaches_the_chef() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.view = View::Cards;
        app.grid_cols.set(1);
        select(&mut app, &m, NodeKey::Agent(5));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Tenant("b".into())),
            "one press: the card below"
        );
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Tenant("b".into())),
            "no card below: stay"
        );
        on_key(&mut app, &m, key(KeyCode::Up));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
        on_key(&mut app, &m, key(KeyCode::Up));
        assert_eq!(
            app.sel_brigade,
            Some(NodeKey::Root),
            "above the top row: the chef"
        );
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
        // A cook picked inside a card (by a click) moves with its card.
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.sel_brigade, Some(NodeKey::Tenant("b".into())));
        // Two cards per row: both on the top row, so down stays and right steps.
        app.grid_cols.set(2);
        select(&mut app, &m, NodeKey::Agent(5));
        on_key(&mut app, &m, key(KeyCode::Down));
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
    }

    #[test]
    fn esc_clears_the_filter_first_then_goes_up_a_level() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.levels = Levels::One;
        app.drill = vec![NodeKey::Agent(5)];
        app.filter = "cook".into();
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.filter.is_empty());
        assert_eq!(
            app.drill,
            vec![NodeKey::Agent(5)],
            "the first esc only clears the filter"
        );
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.drill.is_empty());
        assert_eq!(app.sel_brigade, Some(NodeKey::Agent(5)));
    }

    #[test]
    fn f12_shows_raw_mouse_events_in_the_status_line() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::F(12)));
        on_mouse(&mut app, &m, &Hits::default(), click(3, 4), Instant::now());
        assert!(
            app.status.contains("Down(Left)") && app.status.contains("3,4"),
            "{}",
            app.status
        );
        on_key(&mut app, &m, key(KeyCode::F(12)));
        on_mouse(&mut app, &m, &Hits::default(), click(3, 4), Instant::now());
        assert!(!app.status.contains("Down(Left)"), "{}", app.status);
    }

    #[test]
    fn a_text_box_keeps_the_mouse_so_a_click_can_leave_it() {
        let mut app = App::default();
        assert!(app.wants_mouse());
        for input in [
            Input::Filter("x".into()),
            Input::Answer {
                qid: 1,
                text: Editor::new(false),
            },
            Input::Message {
                agent: 1,
                text: Editor::new(true),
            },
            Input::Chef(Editor::new(true)),
            Input::Assign {
                tenant: "acme".into(),
                text: Editor::new(false),
            },
            Input::Comment {
                qid: 1,
                text: Editor::new(true),
            },
        ] {
            app.input = input;
            assert!(app.wants_mouse(), "{:?}", app.input);
        }
        // Select mode (`y`) outlives a box opened in it.
        app.select = true;
        assert!(!app.wants_mouse());
    }

    #[test]
    fn y_hands_the_mouse_to_the_terminal_until_y_or_esc() {
        let m = model(vec![]);
        let mut app = App::default();
        app.toggles.tab = Tab::Pass;
        app.sync(&m);
        on_key(&mut app, &m, key(KeyCode::Char('y')));
        assert!(!app.wants_mouse());
        on_key(&mut app, &m, key(KeyCode::Down));
        assert!(!app.wants_mouse(), "other keys keep select mode");
        on_key(&mut app, &m, key(KeyCode::Char('y')));
        assert!(app.wants_mouse());
        on_key(&mut app, &m, key(KeyCode::Char('y')));
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.wants_mouse());
    }

    // ----- agent thread -----

    #[test]
    fn t_cycles_the_thread_size_and_esc_leaves_full() {
        let m = model(vec![]);
        let mut app = App::default();
        app.sync(&m);
        assert_eq!(app.toggles.thread, ThreadSize::Half, "half by default");
        on_key(&mut app, &m, ch('t'));
        assert_eq!(app.toggles.thread, ThreadSize::Full);
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert_eq!(
            app.toggles.thread,
            ThreadSize::Half,
            "esc from full goes back to half"
        );
        on_key(&mut app, &m, ch('t'));
        on_key(&mut app, &m, ch('t'));
        assert_eq!(app.toggles.thread, ThreadSize::Hide);
        let h = hits(vec![Target::ThreadSize(ThreadSize::Full)]);
        on_mouse(&mut app, &m, &h, click(1, 0), Instant::now());
        assert_eq!(app.toggles.thread, ThreadSize::Full);
    }

    #[test]
    fn i_writes_to_the_selected_agent_but_not_to_a_commis() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::new(true)
            }
        );
        app.input = Input::None;
        select(&mut app, &m, NodeKey::Agent(9));
        on_key(&mut app, &m, ch('i'));
        assert_eq!(app.input, Input::None);
    }

    // ----- the input box -----

    fn typing(text: Input) -> (App, Model) {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        app.input = text;
        (app, m)
    }

    #[test]
    fn enter_sends_a_multiline_message_whole() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "one\ntwo"),
        });
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Message {
                agent: 8,
                text: "one\ntwo".into()
            })
        );
    }

    #[test]
    fn a_long_paste_is_a_token_in_the_box_and_sent_whole() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "look: "),
        });
        let log = "a\nb\nc\nd";
        on_paste(&mut app, log);
        on_key(&mut app, &m, key(KeyCode::Esc));
        // Kept as a draft with its token; an image path added to the draft keeps it.
        app.put_image(&DraftKey::Message(8), "x.png");
        assert_eq!(
            app.draft(&DraftKey::Message(8)).map(Editor::text),
            Some(format!("look: {log} [image: x.png] "))
        );
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "look: "),
        });
        on_paste(&mut app, log);
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Message {
                agent: 8,
                text: format!("look: {log}")
            })
        );
    }

    #[test]
    fn shift_enter_does_not_send() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "one"),
        });
        assert_eq!(
            on_key(
                &mut app,
                &m,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT)
            ),
            None
        );
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::with_text(true, "one\n")
            }
        );
    }

    #[test]
    fn an_answer_keeps_its_line_breaks() {
        // A draft an older board kept as one line opens with line breaks too.
        let m = model(vec![q(1, 7, QKind::Dialog, Some(3))]);
        let mut app = App::new(Toggles {
            tab: Tab::Pass,
            ..Default::default()
        });
        app.sync(&m);
        app.restore_drafts(crate::tui::drafts::Drafts {
            kept: vec![crate::tui::drafts::Kept {
                key: DraftKey::Answer(1),
                stash: false,
                multiline: false,
                text: "yes".into(),
            }],
        });
        on_key(&mut app, &m, ch('i'));
        let shift_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT);
        assert_eq!(on_key(&mut app, &m, shift_enter), None);
        on_paste(&mut app, "but\nlater");
        let act = on_key(&mut app, &m, key(KeyCode::Enter)).unwrap();
        assert_eq!(
            act,
            Act::Answer {
                qid: 1,
                reply: Reply::Text("yes\nbut\nlater".into())
            }
        );
        // A failed send gives them back.
        assert!(app.keep_unsent(&act));
        assert_eq!(
            app.draft(&DraftKey::Answer(1)).map(Editor::text).as_deref(),
            Some("yes\nbut\nlater")
        );
    }

    #[test]
    fn esc_keeps_the_text_as_a_draft_for_its_addressee() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "half a"),
        });
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert_eq!(
            app.input,
            Input::None,
            "the box closes: the board is free for the pass"
        );
        assert_eq!(
            app.draft(&DraftKey::Message(8))
                .map(Editor::text)
                .as_deref(),
            Some("half a")
        );
        // Another box meanwhile: an answer on the pass, sent; the message's draft stays.
        app.open(Input::Answer {
            qid: 1,
            text: Editor::new(false),
        });
        on_paste(&mut app, "yes");
        assert!(on_key(&mut app, &m, key(KeyCode::Enter)).is_some());
        assert!(
            app.draft(&DraftKey::Answer(1)).is_none(),
            "a sent answer leaves no draft"
        );
        // `i` on the agent again: the draft comes back, the cursor at its end.
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::with_text(true, "half a")
            }
        );
        assert!(
            app.draft(&DraftKey::Message(8)).is_none(),
            "the open box holds it now"
        );
        on_paste(&mut app, " sentence");
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Message {
                agent: 8,
                text: "half a sentence".into()
            })
        );
        assert!(app.draft(&DraftKey::Message(8)).is_none(), "sent: no draft");
    }

    #[test]
    fn a_text_that_failed_to_go_comes_back_as_a_draft() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "one\ntwo"),
        });
        let sent = on_key(&mut app, &m, key(KeyCode::Enter)).unwrap();
        assert!(app.keep_unsent(&sent));
        on_key(&mut app, &m, ch('i'));
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::with_text(true, "one\ntwo")
            }
        );
        // An open box for it keeps its text: the failed one is stashed; once more, nothing.
        assert!(app.keep_unsent(&sent), "the box is open for it: stashed");
        assert_eq!(
            app.stash(&DraftKey::Message(8))
                .map(Editor::text)
                .as_deref(),
            Some("one\ntwo")
        );
        assert!(!app.keep_unsent(&sent), "a stash is there");
        // A newer draft wins; an option has no text.
        assert!(!app.keep_unsent(&Act::Answer {
            qid: 1,
            reply: Reply::Option(2)
        }));
        let assign = Act::Assign {
            tenant: "acme".into(),
            task: "ACME-1".into(),
            note: Some("fast".into()),
        };
        assert!(app.keep_unsent(&assign));
        assert_eq!(
            app.draft(&DraftKey::Assign("acme".into()))
                .map(Editor::text)
                .as_deref(),
            Some("ACME-1 fast")
        );
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn ctrl_s_stashes_the_text_and_a_send_brings_it_back() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "long reply"),
        });
        on_key(&mut app, &m, ctrl('s'));
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::new(true)
            },
            "the box is empty and open"
        );
        assert_eq!(
            app.stash(&DraftKey::Message(8))
                .map(Editor::text)
                .as_deref(),
            Some("long reply")
        );
        on_paste(&mut app, "quick one");
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Message {
                agent: 8,
                text: "quick one".into()
            })
        );
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::with_text(true, "long reply")
            },
            "sent: the stashed text is back in the box"
        );
        assert!(app.stash(&DraftKey::Message(8)).is_none());
    }

    #[test]
    fn ctrl_s_on_an_empty_box_restores_and_on_text_swaps() {
        let (mut app, m) = typing(Input::Chef(Editor::with_text(true, "a")));
        on_key(&mut app, &m, ctrl('s'));
        on_key(&mut app, &m, ctrl('s'));
        assert_eq!(
            app.input,
            Input::Chef(Editor::with_text(true, "a")),
            "empty box: the stash comes back"
        );
        assert!(app.stash(&DraftKey::Chef).is_none());
        on_key(&mut app, &m, ctrl('s'));
        on_paste(&mut app, "b");
        on_key(&mut app, &m, ctrl('s'));
        assert_eq!(
            app.input,
            Input::Chef(Editor::with_text(true, "a")),
            "text and a stash: they swap"
        );
        assert_eq!(
            app.stash(&DraftKey::Chef).map(Editor::text).as_deref(),
            Some("b")
        );
        // Esc keeps both: the box's text as the draft, the stash as it is.
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert_eq!(
            app.draft(&DraftKey::Chef).map(Editor::text).as_deref(),
            Some("a")
        );
        assert_eq!(
            app.stash(&DraftKey::Chef).map(Editor::text).as_deref(),
            Some("b")
        );
    }

    #[test]
    fn a_stash_on_an_answer_goes_to_the_draft_on_send() {
        let (mut app, m) = typing(Input::Answer {
            qid: 1,
            text: Editor::with_text(false, "later"),
        });
        on_key(&mut app, &m, ctrl('s'));
        on_paste(&mut app, "now");
        assert!(on_key(&mut app, &m, key(KeyCode::Enter)).is_some());
        assert_eq!(
            app.input,
            Input::None,
            "the question is answered: no box to reopen"
        );
        assert_eq!(
            app.draft(&DraftKey::Answer(1)).map(Editor::text).as_deref(),
            Some("later")
        );
    }

    #[test]
    fn a_failed_send_with_the_stash_back_in_the_box_is_stashed() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "long"),
        });
        on_key(&mut app, &m, ctrl('s'));
        on_paste(&mut app, "quick");
        let sent = on_key(&mut app, &m, key(KeyCode::Enter)).unwrap();
        assert!(app.keep_unsent(&sent));
        assert_eq!(
            app.stash(&DraftKey::Message(8))
                .map(Editor::text)
                .as_deref(),
            Some("quick")
        );
    }

    #[test]
    fn an_emptied_box_drops_its_draft() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "x"),
        });
        on_key(&mut app, &m, key(KeyCode::Esc));
        on_key(&mut app, &m, ch('i'));
        on_key(&mut app, &m, key(KeyCode::Backspace));
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.draft(&DraftKey::Message(8)).is_none());
    }

    #[test]
    fn drafts_are_kept_per_addressee() {
        let (mut app, m) = typing(Input::Chef(Editor::with_text(true, "to chef")));
        on_key(&mut app, &m, key(KeyCode::Esc));
        app.open(Input::Assign {
            tenant: "acme".into(),
            text: Editor::with_text(false, "ACME-1"),
        });
        on_key(&mut app, &m, key(KeyCode::Esc));
        app.open(Input::Assign {
            tenant: "nova".into(),
            text: Editor::new(false),
        });
        assert_eq!(
            app.input,
            Input::Assign {
                tenant: "nova".into(),
                text: Editor::new(false)
            },
            "nova has none"
        );
        on_key(&mut app, &m, key(KeyCode::Esc));
        app.open(Input::Assign {
            tenant: "acme".into(),
            text: Editor::new(false),
        });
        assert_eq!(
            app.input,
            Input::Assign {
                tenant: "acme".into(),
                text: Editor::with_text(false, "ACME-1")
            }
        );
        assert_eq!(
            app.draft(&DraftKey::Chef).map(Editor::text).as_deref(),
            Some("to chef")
        );
    }

    #[test]
    fn blank_text_is_not_sent() {
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "\n \n"),
        });
        assert_eq!(on_key(&mut app, &m, key(KeyCode::Enter)), None);
        assert!(
            matches!(app.input, Input::Message { .. }),
            "the box stays open"
        );
    }

    #[test]
    fn an_image_key_in_any_box_saves_the_image() {
        let ctrl_v = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL);
        let alt_v = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT);
        let (mut app, m) = typing(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "hi"),
        });
        assert_eq!(
            on_key(&mut app, &m, alt_v),
            Some(Act::SaveImage(DraftKey::Message(8)))
        );
        assert_eq!(
            app.input,
            Input::Message {
                agent: 8,
                text: Editor::with_text(true, "hi")
            },
            "the box stays as it was"
        );
        assert_eq!(
            on_key(&mut app, &m, ctrl_v),
            Some(Act::SaveImage(DraftKey::Message(8)))
        );
        app.input = Input::Chef(Editor::with_text(true, "hi"));
        assert_eq!(
            on_key(&mut app, &m, alt_v),
            Some(Act::SaveImage(DraftKey::Chef))
        );
        let triage = Input::Triage {
            tenant: "t".into(),
            job: "j".into(),
            check: "c".into(),
            ok: true,
            text: Editor::with_text(true, "x"),
        };
        app.input = triage.clone();
        assert_eq!(
            on_key(&mut app, &m, alt_v),
            Some(Act::SaveImage(DraftKey::Triage("t/j/c".into(), true)))
        );
        assert_eq!(app.input, triage);
    }

    #[test]
    fn an_empty_paste_is_an_image_paste() {
        let (mut app, _) = typing(Input::Message {
            agent: 8,
            text: Editor::new(true),
        });
        assert_eq!(
            on_paste(&mut app, ""),
            Some(Act::SaveImage(DraftKey::Message(8)))
        );
        app.input = Input::Answer {
            qid: 1,
            text: Editor::with_text(false, "x"),
        };
        assert_eq!(
            on_paste(&mut app, ""),
            Some(Act::SaveImage(DraftKey::Answer(1)))
        );
        assert_eq!(
            app.input,
            Input::Answer {
                qid: 1,
                text: Editor::with_text(false, "x")
            }
        );
        app.input = Input::None;
        assert_eq!(
            on_paste(&mut app, ""),
            None,
            "nothing open: nothing to save for"
        );
    }

    /// An answer on the pass, an assign, a plan comment: Claude Code's dialog field takes no
    /// image (kitchen-lab, 2026-12-15), so the board saves the clipboard's image to a file
    /// and the text carries its path.
    #[test]
    fn ctrl_v_in_an_answer_assign_or_comment_saves_the_image() {
        let ctrl_v = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL);
        let alt_v = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT);
        let (mut app, m) = typing(Input::Answer {
            qid: 1,
            text: Editor::with_text(false, "x"),
        });
        assert_eq!(
            on_key(&mut app, &m, ctrl_v),
            Some(Act::SaveImage(DraftKey::Answer(1)))
        );
        assert_eq!(
            app.input,
            Input::Answer {
                qid: 1,
                text: Editor::with_text(false, "x")
            },
            "the box stays"
        );
        app.input = Input::Assign {
            tenant: "acme".into(),
            text: Editor::with_text(false, "ACME-1"),
        };
        assert_eq!(
            on_key(&mut app, &m, alt_v),
            Some(Act::SaveImage(DraftKey::Assign("acme".into())))
        );
        app.input = Input::Comment {
            qid: 4,
            text: Editor::new(true),
        };
        assert_eq!(
            on_key(&mut app, &m, ctrl_v),
            Some(Act::SaveImage(DraftKey::Comment(4)))
        );
    }

    #[test]
    fn a_saved_image_goes_into_its_box_or_draft() {
        let (mut app, _) = typing(Input::Assign {
            tenant: "acme".into(),
            text: Editor::with_text(false, "ACME-1 see"),
        });
        app.put_image(&DraftKey::Assign("acme".into()), "C:/s/images/a.png");
        assert_eq!(
            app.input.editor().map(Editor::text).as_deref(),
            Some("ACME-1 see [image: C:/s/images/a.png] ")
        );
        // The box was closed meanwhile: the reference joins its draft.
        app.park();
        app.put_image(&DraftKey::Assign("acme".into()), "C:/s/images/b.png");
        assert_eq!(
            app.draft(&DraftKey::Assign("acme".into()))
                .map(Editor::text)
                .as_deref(),
            Some("ACME-1 see [image: C:/s/images/a.png] [image: C:/s/images/b.png] ")
        );
        // No box and no draft: a new draft holds it.
        app.put_image(&DraftKey::Answer(3), "C:/s/images/c.png");
        assert_eq!(
            app.draft(&DraftKey::Answer(3)).map(Editor::text).as_deref(),
            Some("[image: C:/s/images/c.png] ")
        );
    }

    #[test]
    fn paste_goes_to_the_open_box_only() {
        let (mut app, _) = typing(Input::None);
        on_paste(&mut app, "x");
        assert_eq!(app.input, Input::None);
        app.input = Input::Chef(Editor::new(true));
        on_paste(&mut app, "a\r\nb");
        assert_eq!(app.input, Input::Chef(Editor::with_text(true, "a\nb")));
        app.input = Input::Filter("x".into());
        on_paste(&mut app, "y\nz");
        assert_eq!(app.input, Input::Filter("xy z".into()));
        assert_eq!(app.filter, "xy z");
    }

    #[test]
    fn the_thread_follows_the_selected_agent_while_the_panel_is_open() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        assert_eq!(thread_agent(&app, &m), Some(8));
        select(&mut app, &m, NodeKey::Agent(9));
        assert_eq!(
            thread_agent(&app, &m),
            None,
            "a commis has no session of its own"
        );
        select(&mut app, &m, NodeKey::Agent(8));
        app.toggles.thread = ThreadSize::Hide;
        assert_eq!(thread_agent(&app, &m), None, "nothing to read while hidden");
        app.toggles.thread = ThreadSize::Half;
        app.toggles.tab = Tab::History;
        assert_eq!(thread_agent(&app, &m), None);
    }

    #[test]
    fn with_no_chef_writing_on_the_top_row_starts_one_with_the_message() {
        let i = Inputs {
            agents: vec![agent(5, Role::Sous, None)],
            tenants: tenants(&["a"]),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        };
        let m = build_model(&i, true, None);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Root);
        on_key(&mut app, &m, ch('i'));
        assert_eq!(app.input, Input::Chef(Editor::new(true)));
        for c in "hi".chars() {
            on_key(&mut app, &m, ch(c));
        }
        assert_eq!(
            on_key(&mut app, &m, key(KeyCode::Enter)),
            Some(Act::Chef("hi".into()))
        );
    }

    #[test]
    fn page_keys_scroll_the_thread_and_a_new_agent_starts_at_the_bottom() {
        let m = model(vec![]);
        let mut app = App::default();
        select(&mut app, &m, NodeKey::Agent(8));
        on_key(&mut app, &m, key(KeyCode::PageUp));
        on_key(&mut app, &m, key(KeyCode::PageUp));
        assert_eq!(app.thread_scroll, 2 * THREAD_PAGE);
        on_key(&mut app, &m, key(KeyCode::PageDown));
        assert_eq!(app.thread_scroll, THREAD_PAGE);
        on_key(&mut app, &m, key(KeyCode::Up));
        assert_eq!(
            app.thread_scroll, 0,
            "another agent: back to the newest lines"
        );
        on_key(&mut app, &m, key(KeyCode::PageDown));
        assert_eq!(app.thread_scroll, 0);
    }

    #[test]
    fn filter_narrows_visible_rows() {
        let m = model(vec![]);
        let mut app = App::default();
        on_key(&mut app, &m, ch('/'));
        for c in "T-8".chars() {
            on_key(&mut app, &m, ch(c));
        }
        on_key(&mut app, &m, key(KeyCode::Enter));
        let keys: Vec<_> = visible(&app, &m)
            .iter()
            .map(|r| r.node.key.clone())
            .collect();
        assert_eq!(
            keys,
            vec![NodeKey::Root, NodeKey::Agent(5), NodeKey::Agent(8)]
        );
        on_key(&mut app, &m, key(KeyCode::Esc));
        assert!(app.filter.is_empty());
    }
}
