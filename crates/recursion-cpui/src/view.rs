//! The window: what it keeps, what its parts ask it to do, and how they stand beside each other.
//! The parts: side.rs, chat.rs, composer.rs, materials.rs.

use crate::cards::real;
use crate::daemon::{Daemon, Event};
use crate::icons;
use crate::gear::Spot;
use crate::settings::{step, Page};
use crate::look::{look, tool};
use crate::markdown::Block;
use crate::materials::{Tab, Thing};
use crate::model::{Entry, Kind, Model, Spell};
use cpui::{App, Appearance, Response, Shortcut, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use crate::sys::time::{Duration, Instant};
use std::rc::Rc;

/// Chats kept in memory besides the one open.
const KEPT: usize = 3;
use crate::home::{is_page, WELCOME};

/// The height of the bar at the top.
pub const BAR: u32 = 40;

/// What a click asks for, done once the frame's parts are drawn.
#[derive(Debug, Clone)]
pub enum Act {
    /// A document drawn on is on its way to this box; one in a box is drawn on again, by its path.
    Marked(String),
    MarkAgain(String),
    /// To a page still being drawn on for this box.
    MarkSeek(String),
    Send(Value),
    /// To the change of daemons (update.rs).
    Update(crate::update::Say),
    /// The same, with nothing said while the daemon is away: many a second.
    Quiet(Value),
    /// A window of this project and kind, opened once it is there; given a chat, as its sub-window.
    Create(String, &'static str, Option<String>),
    Open(String),
    /// Off the row of tabs; the chat stays.
    PutAway(String),
    Back,
    Forward,
    Say(String),
    /// What was chosen to be saved was, or not all of it.
    Saved(String, bool),
    /// A chat put away up to a message, or as far as it goes: asked first.
    Archive { panel: String, upto: Option<u64> },
    /// A recap to read, at a message of it.
    Recap { panel: String, id: u64, at: Option<u64> },
    /// Something on Knowledge's page; "": the page.
    Know(String),
    /// An agent's proposal, to be changed before the yes.
    Propose { panel: String, msg: String, by: String, item: Box<crate::books::Item> },
    /// Something of the design this window doesn't do yet.
    NotYet(&'static str),
    Settings(Page),
    /// A text asked for, over all else.
    Read(crate::extras::Reading),
    /// What an agent's turn changed, to look over.
    Changes { panel: String, id: String },
    ChatSettings(String),
    /// To what an agent said last in its chat.
    Latest { panel: String, member: String },
    /// A project's, by its id: a page of its own.
    ProjectSettings(String),
    /// One agent's own, or the form that adds one.
    AgentSettings(String, Option<String>),
    Rename { panel: bool, id: String, name: String },
    RenameAgent { panel: String, id: String, name: String },
    /// What to ask first, and what is sent on a yes: one thing, or a list of them.
    Sure { title: String, text: String, yes: String, then: Value },
    /// Words of a message into the box to write in, or a line that says which one; `doubt`: what is
    /// asked under it is a doubt of it.
    Quote { panel: String, seq: u64, who: String, text: String, doubt: bool },
    /// Words of a document, as an answer to the card it has in its chat.
    QuoteDoc { project: String, id: String, text: String },
    /// The chat goes on from this message of the human's, once what is in the box is sent; none: no more.
    Rewind(Option<(String, String)>),
    /// Put in the chat's box.
    Quoted { panel: String, what: crate::quote::What },
    /// A thread there is.
    Thread(String),
    /// A thread about words of a message.
    Discuss { panel: String, msg: String, quote: String },
    /// A document beside its chat; in a window of its own; in the system's browser.
    Doc { panel: String, id: String },
    /// The materials of the chat in use, or none.
    Drawer(Option<Tab>),
    /// A chat out of the window it is a part of, and off the tabs.
    Off(String),
    /// A part of a window to another window, or to one of its own.
    Out { panel: String, into: Option<String> },
    /// Two parts of a window take each other's place.
    Swap(String, String),
    /// A window's panels become parts of the one on screen.
    Join { panel: String, beside: String, side: &'static str },
    /// A tab beside another.
    Reorder { panel: String, by: String, after: bool },
    DocWindow { panel: String, id: String },
    DocOutside { panel: String, id: String },
    /// A document as a file of its own, by the name it gets: where is asked once its text is here.
    DocSave { panel: String, id: String, name: String },
    /// A copy of a file of the chat's.
    FileSave { panel: String, path: String },
    /// Who is to draw a document.
    DocBy { id: String, webkit: bool },
    /// An address of the net's, in a browser here.
    Page(String),
    /// How putting WebKit on the computer went.
    WebKit(Result<(), String>),
    File { panel: String, path: String },
    /// A picture sent with a message, beside the chat.
    Picture { panel: String, path: String },
    /// A file into what is sent next.
    Attach { panel: String, path: String },
    Materials(Tab),
    PollForm,
    /// The window a tab or a row is of, at the panel of it that was in use.
    Tab(String),
    /// A panel beside the one in use.
    Use(String),
    Split { panel: String, row: bool, kind: &'static str },
}

/// What is written and picked for a chat, not sent yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub files: Vec<String>,
    pub spells: Vec<Spell>,
    pub skill: Option<String>,
    /// Messages quoted as doubted.
    pub doubts: Vec<u64>,
    /// Of a message sent again: what it points to, and the buttons it was sent with.
    pub refs: Vec<Value>,
    pub asks: Vec<String>,
}

impl Draft {
    /// Whether there is something to send: a spell or a Skill alone says nothing.
    pub fn ready(&self) -> bool {
        !self.text.trim().is_empty() || !self.files.is_empty() || !self.refs.is_empty()
    }

    /// This, and what was written after it.
    fn and(mut self, more: Draft) -> Draft {
        fn put<T: PartialEq>(to: &mut Vec<T>, more: Vec<T>) {
            for x in more {
                if !to.contains(&x) {
                    to.push(x);
                }
            }
        }
        if !self.text.trim().is_empty() && !more.text.trim().is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(&more.text);
        put(&mut self.files, more.files);
        put(&mut self.spells, more.spells);
        put(&mut self.doubts, more.doubts);
        put(&mut self.refs, more.refs);
        put(&mut self.asks, more.asks);
        self.skill = self.skill.or(more.skill);
        self
    }
}

/// What was sent, until it is seen in its chat: one that doesn't get there is given back.
pub struct OnWay {
    pub panel: String,
    pub draft: Draft,
    /// The message the chat was to begin again from.
    pub from: Option<String>,
    /// The human's messages there were, and a number the new one comes after.
    known: Vec<String>,
    after: u64,
    pub at: Instant,
    /// The line dropped: the chat, once it is sent whole again, tells.
    lost: bool,
    /// Given back, as it was put in the box: taken out again if it got there after all.
    back: Option<Draft>,
    /// Not sent yet: how many files let in to the chat are still to come for it.
    waits: Option<usize>,
}

impl OnWay {
    pub fn new(panel: &str, draft: Draft, from: Option<String>, chat: &crate::model::Chat) -> OnWay {
        let after = match &from {
            Some(id) => chat.messages.iter().find(|m| m.id == *id).map_or(0, |m| m.seq.saturating_sub(1)),
            None => chat.messages.last().map_or(0, |m| m.seq),
        };
        let known = chat.messages.iter().filter(|m| m.from == "you" && m.seq > after).map(|m| m.id.clone()).collect();
        OnWay { panel: panel.into(), draft, from, known, after, at: Instant::now(), lost: false, back: None, waits: None }
    }

    fn message(&self) -> Value {
        let mut m = crate::composer::message(&self.panel, &self.draft);
        if let Some(from) = &self.from {
            (m["t"], m["msg"]) = (json!("ws_rewind"), json!(from));
        }
        m
    }

    /// Held here till the files it goes with are let in.
    fn held(&self) -> bool {
        self.waits.is_some() && !self.lost
    }
}

/// Files asked to be let in: for which box, which sending up from a browser it is (0: the daemon is
/// asked), and what came of it.
pub struct Letter {
    pub to: String,
    pub id: u64,
    pub came: Option<Vec<String>>,
}

/// How many files the daemon is asked to let in to a chat: it answers with their paths.
fn letting_in(m: &Value, panel: &str) -> Option<usize> {
    match m["t"].as_str()? {
        "image_paste" | "doc_mark" if m["panel"] == panel => Some(1),
        "files_grant" if m["panel"] == panel => Some(m["paths"].as_array().map_or(0, Vec::len)),
        _ => None,
    }
}

/// Writes a file whole or not at all.
#[cfg(target_arch = "wasm32")]
pub fn keep(to: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    crate::sys::fs::write(to, data)
}

/// Writes a file whole or not at all.
#[cfg(not(target_arch = "wasm32"))]
pub fn keep(to: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = to.with_extension(format!("{}.tmp", crate::sys::id()));
    let put = || {
        let mut f = crate::sys::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        crate::sys::fs::rename(&tmp, to)
    };
    put().inspect_err(|_| drop(crate::sys::fs::remove_file(&tmp)))
}

/// How the window was left, kept beside the daemon's data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// A theme, or a family of them (look.rs); the font it writes in, if not its own.
    pub theme: String,
    pub font: String,
    /// The language, "" for the system's: the daemon's word, kept for the first look of the next window.
    pub lang: String,
    /// The fixed-width one; terminals' size, and whether they are dark in a light theme too.
    pub mono: String,
    pub term_px: u8,
    pub term_dark: bool,
    pub side: f32,
    pub side_open: bool,
    /// Chats alone, without their projects.
    pub flat: bool,
    pub agents: bool,
    /// The accounts' limits under it, unfolded.
    pub usage: bool,
    pub folded: Vec<String>,
    /// Chats whose sub-windows are icons beside their tab.
    pub subs_folded: Vec<String>,
    pub materials: f32,
    /// How wide the Tasks page's list is.
    pub tasks: f32,
    /// When each chat was last looked at, or an agent of it on the Tasks page (`chat/agent`), and since
    /// when that is kept: what was done before is not new.
    pub seen: std::collections::BTreeMap<String, u64>,
    pub seen_from: u64,
    /// How high the text in the box to write in is, by its edge; 0: as its lines.
    pub box_high: f32,
    /// How large everything is drawn; 1: as the app at 100%.
    pub zoom: f32,
    /// Those closed that were there when the list of them was last open.
    pub closed_seen: Option<Vec<String>>,
    /// An agent's changes in one column, not before and after beside each other.
    pub diff_one: bool,
    /// What the ＋ opened last: a window or a sub-window, and its kind.
    pub sub: bool,
    pub kind: String,
    pub last_agent: crate::join::Last,
    /// Accounts whose agents a question on Welcome doesn't go to.
    pub welcome_off: Vec<String>,
    pub dash: crate::dash::Pick,
    /// Where each chat's whiteboard was put, and its size.
    pub boards: std::collections::BTreeMap<String, [f32; 4]>,
    /// How large each browser's page is drawn, where not at 100%; and as how wide a page or a document
    /// is, where not as its place.
    pub web_zoom: std::collections::BTreeMap<String, f32>,
    pub web_wide: std::collections::BTreeMap<String, u16>,
    /// Documents to be drawn by WebKit (true) or by Blitz, whatever is in them.
    pub doc_by: std::collections::BTreeMap<String, bool>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { theme: "fam:default".into(), font: String::new(), lang: String::new(), mono: String::new(), term_px: crate::term::SIZE, term_dark: false, side: 280.0, side_open: true, flat: false, agents: true, usage: false, folded: vec![], subs_folded: vec![], materials: 380.0, tasks: 400.0, seen: Default::default(), seen_from: 0, box_high: 0.0, zoom: 1.0, closed_seen: None, diff_one: false, sub: false, kind: "terminal".into(), last_agent: Default::default(), welcome_off: vec![], dash: Default::default(), boards: Default::default(), web_zoom: Default::default(), web_wide: Default::default(), doc_by: Default::default() }
    }
}

/// Words selected in the chat, kept while the menu beside them is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Selected {
    pub msg: String,
    pub text: String,
    pub at: (f32, f32),
    /// Where its menu is drawn: a press there is for it.
    pub menu: cpui::Rect,
}

#[derive(Default)]
pub struct PollForm {
    pub question: String,
    pub description: String,
    pub options: Vec<String>,
}

#[derive(Default)]
pub struct Renaming {
    pub panel: bool,
    /// An agent's: the chat it is in.
    pub chat: Option<String>,
    pub id: String,
    pub name: String,
}

pub struct Window {
    /// The keyboard was the input box's in the last frame.
    pub typing: bool,
    pub home: PathBuf,
    /// The computer it is of, when not this one (remote.rs).
    pub far: Option<String>,
    pub hosts: crate::hosts::Hosts,
    pub browse: crate::browse::Browse,
    /// What is done in the background says, once it is.
    later: (std::sync::mpsc::Sender<Act>, std::sync::mpsc::Receiver<Act>),
    /// It draws the lights that close and minimize it.
    bare: bool,
    daemon: Option<Daemon>,
    pub model: Model,
    /// Why the daemon isn't joined, while it isn't.
    pub away: Option<String>,
    pub open: Option<String>,
    /// The chats opened, the latest last: those kept in memory.
    pub recent: Vec<String>,
    /// The chats on the row of tabs.
    pub tabs: Vec<String>,
    /// Where one has been, and what of it was gone back from.
    been: Vec<String>,
    ahead: Vec<String>,
    pub acts: Vec<Act>,
    pub drafts: HashMap<String, Draft>,
    /// The rows of each chat on screen, by its `rev`.
    pub lines: HashMap<String, (u64, Vec<crate::chat::Row>)>,
    /// Those beside the one in use; the panel last in use of each window; which way the keys split.
    pub panes: HashMap<String, crate::split::Pane>,
    /// In Parallel (cards.rs): where each chat's cards are, what each card has; the card in use, and
    /// the one whose box takes the keyboard next.
    pub decks: HashMap<String, crate::cards::Deck>,
    pub carded: HashMap<String, crate::model::Chat>,
    pub card: Option<String>,
    pub card_focus: Option<String>,
    /// Where each part of a divided window is, and the part that takes files dropped on it: one alone.
    pub parts: HashMap<String, cpui::Rect>,
    pub files_to: Option<String>,
    /// The card files are dragged over: they go to it, not to the chat.
    pub files_over: Option<String>,
    /// The files dropped went to a card.
    pub dropped: bool,
    pub spots: HashMap<String, String>,
    pub splitting: bool,
    /// The sub-window looked at in the place of each chat, not the chat.
    pub shown: HashMap<String, String>,
    /// One that leaves the window it is a part of, one that stays there, and whether it has a tab then.
    loose: Option<(String, String, bool)>,
    /// The window each panel was in, as of `Model::told`.
    homes: (u64, HashMap<String, String>),
    pub read: HashMap<String, (u64, Rc<Vec<Block>>)>,
    pub unfolded: HashSet<String>,
    /// The chat something was just unfolded in, which doesn't keep to its end till it is back there.
    pub kept: Option<(String, u8)>,
    /// Whether each chat was at its end when last drawn.
    pub at_end: HashMap<String, bool>,
    pub cards: crate::openui::Kept,
    pub prefs: Prefs,
    /// The theme set last.
    themed: String,
    saved: Prefs,
    pub selected: Option<Selected>,
    /// The message and the words the other button's menu was opened on, and these words again,
    /// until others are selected: no menu beside them.
    pub menu_quote: Option<(String, String)>,
    pub hushed: Option<String>,
    /// A message of a chat to scroll to, by its number: a link to it was pressed.
    pub go: Option<(String, u64)>,
    pub hush: bool,
    pub voice: crate::voice::Voice,
    /// The chat and its message to begin again from, and what the box held before.
    pub rewinding: Option<(String, String)>,
    pub held: Option<Draft>,
    pub on_way: Vec<OnWay>,
    /// Files each chat is still to be told are let in, in the order asked: how many each time.
    pub letting: HashMap<String, std::collections::VecDeque<usize>>,
    saving: crate::settings::Saving,
    /// Each time by itself, in the order asked, of a chat and the cards of it: the daemon answers to the chat.
    pub letters: HashMap<String, std::collections::VecDeque<Letter>>,
    /// Asked to close, and since when: it does once boards are kept (board.rs), or once `warned`.
    pub leaving: Option<Instant>,
    /// Where a board that couldn't be kept waits.
    pub boards_at: PathBuf,
    pub closing: bool,
    pub warned: bool,
    waker: Option<cpui::Waker>,
    /// Prefs couldn't be written then.
    unsaved: Option<Instant>,
    pub mention: crate::composer::Mention,
    /// The box to write in made tall; its row of formats shown.
    pub tall: bool,
    pub formats: bool,
    pub search: String,
    pub materials: Option<Tab>,
    pub mat: crate::materials::State,
    pub find: crate::find::State,
    pub poll: PollForm,
    pub renaming: Renaming,
    pub set: crate::settings::State,
    pub ask: crate::home::Ask,
    pub dash: crate::dash::State,
    pub tasks: crate::tasks::State,
    /// What was on screen in the last frame.
    pub looked: Option<String>,
    pub asked_accounts: bool,
    /// When their numbers were last asked for again.
    pub asked_usage: u64,
    /// The terminals shown, each with its screen.
    pub terms: HashMap<String, crate::term::Term>,
    /// One has the keyboard, or a page.
    pub in_term: bool,
    pub web: crate::web::Web,
    pub markup: crate::markup::Markup,
    pub media: crate::media::Media,
    pub recaps: crate::recaps::State,
    /// An agent's changes, while they are looked at.
    pub changes: Option<crate::changes::Looking>,
    pub wiki: crate::wiki::State,
    pub know: crate::know::State,
    pub update: Option<crate::update::Note>,
    pub fresh: crate::update::Releases,
    /// The chat to go to once it is there.
    going: Option<String>,
    /// The chats whose whiteboard is open; over all of the window; where it was taken hold of.
    pub boards: HashSet<String>,
    pub sheets: HashMap<String, crate::board::Sheet>,
    pub board_full: bool,
    pub board_held: Option<((f32, f32), [f32; 4])>,
    /// The terminal a CLI logs in with, its title, and whether it was logged in before.
    pub setup: Option<(String, String, bool)>,
    /// A Claude token being entered.
    pub token: Option<crate::token::Entry>,
    pub server: Option<crate::server::Entry>,
    /// The CLIs were asked for since the line is there.
    pub clis_asked: bool,
    /// A task being sent back, and with what words (stuck.rs).
    pub sent_back: Option<(String, String)>,
    /// The project a window was asked for in, and those there before it.
    coming: Option<(String, Vec<String>)>,
    /// It is to be a chat, to be set up before the first words.
    making: bool,
    /// What has the tab of the window on screen: where closing a sub-window goes.
    over: Option<String>,
    /// The project last on screen: what is closed there gives way to a tab of it first.
    place: Option<String>,
    #[cfg(test)]
    pub sent: std::cell::RefCell<Vec<Value>>,
    sure: (String, String, String, Value),
    /// How much of the sidebar is in sight, 0 to 1.
    pub sight: f32,
    /// CPUI's own words were set to the language too.
    spoken: bool,
    /// Where the log is: how far down, and how far it goes.
    #[cfg(test)]
    pub at: (f32, f32),
    /// The words selected, wherever they are.
    #[cfg(test)]
    pub picked: String,
}

impl Window {
    pub fn new(home: PathBuf, bare: bool) -> Window {
        let prefs: Prefs = crate::sys::fs::read(home.join("cpui.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        crate::i18n::choose(&prefs.lang);
        Window {
            boards_at: if home.as_os_str().is_empty() { home.clone() } else { home.join("board-drafts") },
            home,
            far: None,
            hosts: Default::default(),
            browse: Default::default(),
            later: std::sync::mpsc::channel(),
            bare,
            daemon: None,
            model: Model::default(),
            away: Some(tr!("連線中…").into()),
            open: None,
            recent: vec![],
            tabs: vec![],
            been: vec![],
            ahead: vec![],
            acts: vec![],
            drafts: HashMap::new(),
            lines: Default::default(),
            panes: HashMap::new(),
            decks: Default::default(),
            carded: HashMap::new(),
            card: None,
            card_focus: None,
            parts: HashMap::new(),
            files_to: None,
            files_over: None,
            dropped: false,
            spots: HashMap::new(),
            shown: Default::default(),
            loose: None,
            splitting: true,
            homes: Default::default(),
            read: HashMap::new(),
            unfolded: HashSet::new(),
            kept: None,
            at_end: Default::default(),
            cards: HashMap::new(),
            saved: prefs.clone(),
            prefs,
            themed: String::new(),
            spoken: false,
            selected: None,
            menu_quote: None,
            hushed: None,
            go: None, hush: false,
            voice: Default::default(),
            rewinding: None,
            held: None,
            on_way: vec![],
            letting: HashMap::new(),
            saving: Default::default(),
            letters: HashMap::new(),
            leaving: None,
            closing: false,
            warned: false,
            waker: None,
            unsaved: None,
            mention: Default::default(),
            tall: false,
            formats: false,
            search: String::new(),
            materials: None,
            mat: Default::default(),
            find: Default::default(),
            poll: PollForm::default(),
            renaming: Renaming::default(),
            set: Default::default(),
            token: None,
            server: None,
            clis_asked: false,
            sent_back: None,
            ask: Default::default(),
            tasks: Default::default(),
            looked: None,
            dash: Default::default(),
            asked_accounts: false,
            asked_usage: 0,
            terms: HashMap::new(),
            in_term: false,
            web: Default::default(),
            markup: Default::default(),
            media: Default::default(),
            recaps: Default::default(),
            changes: None,
            wiki: Default::default(),
            know: Default::default(),
            update: None,
            fresh: Default::default(),
            going: None,
            boards: HashSet::new(),
            sheets: HashMap::new(),
            board_full: false,
            board_held: None,
            setup: None,
            coming: None,
            making: false,
            over: None,
            place: None,
            typing: false,
            #[cfg(test)]
            sent: Default::default(),
            sure: Default::default(),
            sight: 1.0,
            #[cfg(test)]
            at: (0.0, 0.0),
            #[cfg(test)]
            picked: String::new(),
        }
    }

    pub fn send(&self, m: Value) {
        let m = crate::cards::addressed(m);
        #[cfg(test)]
        self.sent.borrow_mut().push(m.clone());
        if let Some(d) = &self.daemon {
            d.send(m);
        }
    }

    fn show_chat(&mut self, panel: &str) {
        let of = |w: &Window, p: &str| w.base(p).to_string();
        // Beside each other, each chat keeps its own.
        let keeps = self.open.as_ref().is_some_and(|o| self.together(o, panel) || of(self, o) == of(self, panel));
        self.turn_to(panel);
        self.selected = None;
        self.set.project = None;
        if !keeps {
            self.mat = Default::default();
        }
        if is_page(panel) {
            // Its numbers and its box as new.
            self.dash.again();
            self.ask.focus = true;
            return;
        }
        let head = self.head(panel).to_string();
        if !self.tabs.contains(&head) {
            self.tabs.push(head.clone());
        }
        self.over = Some(self.base(panel).to_string());
        self.place = self.project_of(panel).map(|p| p.id.clone());
        if !self.is_chat(panel) {
            if let Some(t) = self.terms.get_mut(panel) {
                t.focus = true;
            }
            return;
        }
        if self.materials == Some(Tab::Set) {
            // The settings stay out, now of this one: what its project has may not be known yet.
            let here = self.place.clone();
            self.ask_extras(here.as_deref());
        }
        self.recent.retain(|p| p != panel);
        self.recent.push(panel.into());
        let shown = self.beside(panel);
        while self.recent.len() > KEPT + 1 {
            let Some(i) = self.recent.iter().position(|p| !shown.contains(p)) else { break };
            let gone = self.recent.remove(i);
            self.model.chats.remove(&gone);
            // Come back, its count of changes begins anew: these lines would pass for its own.
            self.no_cards(&gone);
        }
        self.send(json!({ "t": "ws_attach", "panel": panel }));
    }

    pub fn open(&mut self, panel: &str) {
        if self.open.as_deref() == Some(panel) {
            // Its tab, pressed over its settings, goes back to it.
            self.set.project = None;
            return;
        }
        if self.open.as_ref().is_some_and(|o| self.together(o, panel)) {
            // Only from one to the other beside it: no step to go back by.
            self.show_chat(panel);
            self.mention.focus = self.is_chat(panel);
            return;
        }
        self.been.extend(self.open.clone());
        self.ahead.clear();
        self.show_chat(panel);
    }

    pub fn can_go(&self) -> (bool, bool) {
        (!self.been.is_empty() || self.set.project.is_some(), !self.ahead.is_empty())
    }

    /// The project a chat is of.
    /// Where to go when the tab on screen goes: the last one of its project, else of any.
    fn next_tab(&self) -> Option<&String> {
        let near = |t: &&String| self.place.is_some() && self.project_of(t).map(|p| &p.id) == self.place.as_ref();
        self.tabs.iter().rev().find(near).or(self.tabs.last())
    }

    pub fn project_of(&self, panel: &str) -> Option<&crate::model::Project> {
        self.model.projects.iter().find(|p| p.chats.iter().any(|c| c.panel == panel))
    }

    /// Where the files a chat speaks of are read from.
    pub fn root_of(&self, panel: &str) -> PathBuf {
        let panel = real(panel);
        let own = |p: &'_ crate::model::Project| p.chats.iter().find(|c| c.panel == panel).and_then(|c| c.cwd.clone()).unwrap_or_else(|| p.cwd.clone());
        crate::remote::root(panel, &self.project_of(panel).map_or(String::new(), own))
    }

    /// Does something that may wait for another computer (`far`) without the window waiting for it.
    pub fn soon(&mut self, waker: cpui::Waker, far: bool, f: impl FnOnce() -> Option<Act> + Send + 'static) {
        if !far {
            return self.acts.extend(f());
        }
        let to = self.later.0.clone();
        let _ = crate::sys::thread::Builder::new().name("soon".into()).spawn(move || {
            if let Some(a) = f() {
                let _ = to.send(a);
                waker.wake();
            }
        });
    }

    /// Files of this computer dropped on another's chat: its agents can't read them here. Pictures
    /// are sent over as pasted ones are.
    pub fn take_over(&mut self, waker: cpui::Waker, panel: &str, files: Vec<PathBuf>) {
        #[cfg(target_arch = "wasm32")]
        return self.send_files(waker, panel, files);
        #[cfg(not(target_arch = "wasm32"))]
        for f in files {
            let (panel, name) = (panel.to_string(), f.file_name().unwrap_or_default().to_string_lossy().into_owned());
            self.soon(waker.clone(), true, move || Some(match crate::remote::picture(&panel, &f) {
                Some(m) => Act::Send(m),
                None => Act::Say(tr!("「{name}」在這台電腦上，那台的 agent 讀不到：只有圖片能直接丟過去")),
            }));
        }
    }

    pub fn entry(&self, panel: &str) -> Option<&Entry> {
        self.model.projects.iter().flat_map(|p| &p.chats).find(|c| c.panel == panel)
    }

    pub fn is_chat(&self, panel: &str) -> bool {
        self.entry(panel).is_none_or(|c| c.kind == Kind::Chat)
    }

    pub fn is_terminal(&self, panel: &str) -> bool {
        self.entry(panel).is_some_and(|c| c.kind == Kind::Terminal)
    }

    /// The chat a sub-window is of, or the window itself: what has the tab.
    pub fn head<'a>(&'a self, panel: &'a str) -> &'a str {
        let top = self.entry(panel).and_then(|c| c.under.as_deref()).unwrap_or(panel);
        self.entry(top).map_or(top, |c| &c.lead)
    }

    pub fn title_of(&self, panel: &str) -> &str {
        self.entry(panel).map_or("", |c| c.title.as_str())
    }

    /// Something the daemon refused; what is to be said of it, unless it is said where it was asked for.
    fn told_off(&mut self) -> Option<String> {
        if let Some(e) = self.model.error.take() {
            self.set.fields.refused();
            self.saving.clear();
            self.know.unlock();
            self.ask.sending = false;
            self.server.iter_mut().for_each(crate::server::Entry::refused);
            // It doesn't say which was refused.
            self.refused();
            // The form of an agent that couldn't be added says so itself.
            let told = self.mat.set.refused(&e) | self.panes.values_mut().fold(false, |t, p| p.mat.set.refused(&e) | t);
            if !told {
                return Some(e);
            }
        }
        None
    }

    fn take_in(&mut self, ui: &mut Ui<'_>) {
        let Some(d) = self.daemon.take() else { return };
        while let Ok(e) = d.events.try_recv() {
            match e {
                Event::Joined => {
                    self.away = None;
                    self.media.again();
                    self.asked_accounts = true;
                    d.send(json!({ "t": if self.prefs.usage { "accounts_refresh" } else { "accounts_list" } }));
                    self.dash.again();
                    self.model.books.again();
                    d.send(json!({ "t": "ws_roster" }));
                    // Agents' browsers are here.
                    if crate::web::kit() {
                        d.send(json!({ "t": "browser_host" }));
                    }
                    d.send(json!({ "t": "recent_chats" }));
                    // What was missed while away comes with the chat.
                    for p in self.open.as_ref().map_or(vec![], |p| self.beside(p)).iter().filter(|p| self.is_chat(p) && !is_page(p)) {
                        d.send(json!({ "t": "ws_attach", "panel": p }));
                    }
                }
                Event::Dropped(why) => {
                    self.away = Some(why);
                    self.saving.clear();
                    // Whether it was let in isn't known: its form can be sent again, or is shut when it is there.
                    self.mat.set.refused(tr!("連線斷了"));
                    self.panes.values_mut().for_each(|p| drop(p.mat.set.refused(tr!("連線斷了"))));
                    self.model.dropped();
                    self.on_way.iter_mut().for_each(|s| s.lost = true);
                    self.letting.clear();
                    self.letters.clear();
                    self.marks_back(None);
                    self.know.unlock();
                    self.ask.sending = false;
                    self.clis_asked = false;
                    self.server.iter_mut().for_each(crate::server::Entry::refused);
                    self.terms.values_mut().for_each(crate::term::Term::lost);
                    self.web.lost();
                    self.mat.docs_lost();
                }
                Event::Update(n) => self.update = n,
                Event::Got(m) => {
                    // The daemon says things of chats let go of, too: not taken back in for that.
                    let other = m["t"] == "ws_state" && !self.recent.iter().any(|p| m["panel"] == p.as_str());
                    if !other {
                        self.got(m);
                    }
                }
            }
        }
        self.daemon = Some(d);
        self.term_news(ui);
        self.follow();
        if let Some(e) = self.told_off() {
            ui.toast(e).key("error");
        }
        for s in std::mem::take(&mut self.model.said) {
            ui.toast(s);
        }
        if let Some((panel, id)) = self.model.thread.take() {
            if self.open.as_ref() == Some(&panel) {
                self.materials = Some(Tab::Threads);
                self.mat.show(Thing::Thread(id));
            }
        }
    }

    /// One of the daemon's messages; and whether what was sent is there by it.
    pub fn got(&mut self, m: Value) {
        if m["t"] == "dir_list" {
            return self.looked_in(m);
        }
        #[cfg(target_arch = "wasm32")]
        if m["t"] == "file_ticket" {
            return self.ticket(&m);
        }
        if m["t"] == "ws_unqueued" {
            return self.taken_back(m);
        }
        let whole = (m["t"] == "ws_state").then(|| m["panel"].as_str().unwrap_or_default().to_string());
        self.model.apply(m);
        if !self.saving.is_empty() {
            crate::settings::known(&self.model, &mut self.saving);
        }
        // An error doesn't say what it is of: with changes waited for it is taken for theirs, and
        // they are shown all the same if they come.
        if let (Some(e), Some(v)) = (&self.model.error, &mut self.changes) {
            if !self.model.sides.contains_key(&v.id) {
                v.gone = Some(e.clone());
            }
        }
        for (panel, paths, mark) in std::mem::take(&mut self.model.granted) {
            if mark.is_null() {
                self.came(panel, 0, paths);
            } else if let Some((key, paths)) = self.mark_came(paths, &mark) {
                self.came(panel, key, paths);
            }
        }
        // No answer about its files: not kept from the human any longer.
        while let Some(i) = self.on_way.iter().position(|s| s.held() && s.at.elapsed() >= Duration::from_secs(30)) {
            let panel = self.on_way[i].panel.clone();
            self.letting.remove(&panel);
            let all = self.letters.remove(real(&panel)).unwrap_or_default();
            let (gone, stay): (std::collections::VecDeque<_>, _) = all.into_iter().partition(|l| l.to == panel);
            self.letters.insert(real(&panel).into(), stay);
            self.not_sent(&panel);
            self.marks_back(Some(&panel));
            // Those that did come, behind one that didn't.
            gone.into_iter().filter_map(|l| l.came).for_each(|paths| self.files_to_box(&panel, paths));
            self.hand_out(real(&panel));
        }
        self.on_way.retain(|s| s.lost || s.at.elapsed() < Duration::from_secs(30));
        let mut i = 0;
        while i < self.on_way.len() {
            let s = &self.on_way[i];
            if s.held() {
                i += 1;
                continue;
            }
            let there = self.model.chats.get(real(&s.panel)).and_then(|c| {
                let new = c.messages.iter().rev().take_while(|m| m.seq > s.after && s.waits.is_none());
                new.filter(|m| m.from == "you" && m.text.trim() == s.draft.text.trim() && !s.known.contains(&m.id)).last().map(|m| m.id.clone())
            });
            if let Some(id) = there {
                let s = self.on_way.remove(i);
                // One message is one of them.
                self.on_way.iter_mut().filter(|o| real(&o.panel) == real(&s.panel)).for_each(|o| o.known.push(id.clone()));
                if s.back.is_some() && s.back.as_ref() == self.drafts.get(&s.panel) {
                    self.drafts.remove(&s.panel);
                    self.rewinding.take_if(|r| r.0 == s.panel);
                }
            } else if s.lost && whole.as_deref() == Some(real(&s.panel)) {
                self.give_back(i);
                self.on_way.remove(i);
                self.model.said.push(tr!("斷線時送出的訊息沒有送到，已放回輸入框").into());
            } else {
                i += 1;
            }
        }
    }

    /// What one asking brought. A small file sent up from a browser may be there before a large one
    /// asked for first: it waits, or it would go with the other's message.
    pub fn came(&mut self, panel: String, id: u64, paths: Vec<String>) {
        let chat = real(&panel).to_string();
        let Some(l) = self.letters.get_mut(&chat).and_then(|all| all.iter_mut().find(|l| l.id == id && l.came.is_none())) else {
            // Given up on meanwhile: what waits now waits for others.
            return self.files_to_box(&panel, paths);
        };
        l.came = Some(paths);
        self.hand_out(&chat);
    }

    /// Files into what is being written, whatever else waits.
    fn files_to_box(&mut self, panel: &str, paths: Vec<String>) {
        let d = self.drafts.entry(panel.into()).or_default();
        for p in paths {
            if !d.files.contains(&p) {
                d.files.push(p);
            }
        }
        self.markup.tie(d);
    }

    /// What is there of a chat's askings, as far as nothing before it is still to come.
    pub fn hand_out(&mut self, chat: &str) {
        while let Some(l) = self.letters.get_mut(chat).and_then(|all| all.pop_front_if(|l| l.came.is_some())) {
            self.let_in(l.to, l.came.unwrap_or_default());
        }
    }

    /// Files a chat may use now: of the message that waits for them, else of what is in the box.
    fn let_in(&mut self, panel: String, paths: Vec<String>) {
        let asked = self.letting.get_mut(&panel).and_then(|c| c.pop_front()).unwrap_or(0);
        let held = self.on_way.iter().position(|s| s.panel == panel && s.held() && s.waits > Some(0));
        let short = paths.len() < asked;
        let d = match held {
            Some(i) => &mut self.on_way[i].draft,
            None => self.drafts.entry(panel.clone()).or_default(),
        };
        for p in paths {
            if !d.files.contains(&p) {
                d.files.push(p);
            }
        }
        self.markup.tie(d);
        let Some(i) = held else { return };
        self.on_way[i].waits = self.on_way[i].waits.map(|n| n - 1);
        if short {
            // Not without one of its files; those still to come go into the box as well.
            self.not_sent(&panel);
        }
    }

    /// Those with all their files go, in the order each chat's were written. Not while the daemon's
    /// messages are taken in: it is out of the window then, and nothing gets to it.
    fn send_held(&mut self) {
        let mut stay: Vec<String> = Vec::new();
        for i in 0..self.on_way.len() {
            let s = &mut self.on_way[i];
            if !s.held() || stay.contains(&s.panel) {
                continue;
            }
            if s.waits > Some(0) {
                stay.push(s.panel.clone());
                continue;
            }
            (s.waits, s.at) = (None, Instant::now());
            let m = s.message();
            self.send(m);
        }
    }

    /// What is written goes, once the files asked for before it are let in.
    pub fn send_draft(&mut self, panel: &str, draft: Draft, from: Option<String>, chat: &crate::model::Chat) {
        let mut s = OnWay::new(panel, draft, from, chat);
        for s in &s.draft.spells {
            *self.model.spell_uses.entry(s.name.clone()).or_default() += 1;
        }
        let held = || self.on_way.iter().filter(|s| s.panel == panel && s.held());
        let left = self.files_coming(panel);
        if left > 0 || held().next().is_some() {
            s.waits = Some(left);
            self.marks_taken(panel, s.from.as_deref());
        } else {
            self.send(s.message());
        }
        self.on_way.push(s);
    }

    /// How many times the daemon is still to say what it let in, for what is written now; asked in
    /// this frame too.
    pub fn files_coming(&self, panel: &str) -> usize {
        let asked = self.acts.iter().filter(|a| matches!(a, Act::Send(m) if letting_in(m, panel).is_some())).count();
        let theirs: usize = self.on_way.iter().filter(|s| s.panel == panel && s.held()).filter_map(|s| s.waits).sum();
        (self.letting.get(panel).map_or(0, |c| c.len()) + asked).saturating_sub(theirs)
    }

    /// Something was refused: all that may have been it is in the box again, the latest first, so
    /// that they stand there as written.
    fn refused(&mut self) {
        self.marks_back(None);
        self.letting.clear();
        self.letters.clear();
        for i in (0..self.on_way.len()).rev() {
            if self.on_way[i].held() {
                self.give_back(i);
                self.on_way.remove(i);
            } else if !self.on_way[i].lost && self.on_way[i].back.is_none() {
                self.give_back(i);
            }
        }
    }

    /// What a chat still held never left: in the box again, as written.
    pub fn not_sent(&mut self, panel: &str) {
        self.marks_freed(panel);
        for i in (0..self.on_way.len()).rev() {
            if self.on_way[i].panel == panel && self.on_way[i].held() {
                self.give_back(i);
                self.on_way.remove(i);
            }
        }
        self.model.said.push(tr!("附件沒有加進來，訊息還沒送出，已放回輸入框").into());
    }

    /// One that waited for its agents, in the box again, before what was written since.
    fn taken_back(&mut self, mut m: Value) {
        let Ok(x) = serde_json::from_value::<crate::model::Msg>(m["msg"].take()) else { return };
        let chat = m["panel"].as_str().unwrap_or_default().to_string();
        let (panel, text) = self.box_of(&chat, &x);
        let back = Draft { text, files: x.files, spells: x.spells, skill: x.skill, refs: x.refs, asks: x.asks, ..Draft::default() };
        let now = self.drafts.remove(&panel).unwrap_or_default();
        self.drafts.insert(panel.clone(), back.and(now));
        if self.open.as_ref() == Some(&chat) {
            self.to_box(&panel);
        }
    }

    /// The box a message of the human's was written in, or goes back to: its agent's card, in Parallel
    /// one said to it alone. In the box for everyone such a one has to name them.
    fn box_of(&self, chat: &str, m: &crate::model::Msg) -> (String, String) {
        let c = self.model.chats.get(chat);
        match (c.filter(|c| c.mode.parallel), &m.to[..]) {
            (Some(c), [one]) if c.members.iter().any(|m| m.id == *one) => (crate::cards::key(chat, one), m.text.clone()),
            (None, _) => (chat.into(), self.model.chats.get(chat).map_or_else(|| m.text.clone(), |c| c.said(m).into())),
            _ => (chat.into(), m.text.clone()),
        }
    }

    /// What was sent, in the box again, before what was written since.
    fn give_back(&mut self, i: usize) {
        let s = &mut self.on_way[i];
        let now = self.drafts.remove(&s.panel).unwrap_or_default();
        let from = s.from.as_ref().filter(|id| self.rewinding.is_none() && self.model.chats.get(real(&s.panel)).is_some_and(|c| c.messages.iter().any(|m| m.id == **id)));
        let d = match from {
            Some(id) => {
                self.rewinding = Some((s.panel.clone(), id.clone()));
                self.held = Some(now);
                s.draft.clone()
            }
            None => s.draft.clone().and(now),
        };
        s.back = Some(d.clone());
        let panel = s.panel.clone();
        self.drafts.insert(panel.clone(), d);
        self.to_box(&panel);
    }

    /// What was closed elsewhere goes from here too; with nothing open, the first chat is.
    pub fn follow(&mut self) {
        if self.homes.0 != self.model.told {
            self.moved();
        }
        self.arrange();
        self.attend();
    }

    /// Windows were changed: one that lost the panel standing for it, or in use, goes on with another.
    fn moved(&mut self) {
        let now: HashMap<String, String> = self.model.projects.iter().flat_map(|p| &p.chats).map(|c| (c.panel.clone(), c.window.clone())).collect();
        let was = std::mem::replace(&mut self.homes, (self.model.told, now)).1;
        let all = self.model.projects.iter().flat_map(|p| &p.chats);
        let next = |p: &mut String| {
            if self.homes.1.contains_key(p) || is_page(p) {
                return;
            }
            if let Some(c) = was.get(p).and_then(|w| all.clone().find(|c| c.window == *w)) {
                *p = c.lead.clone();
            }
        };
        self.tabs.iter_mut().chain(&mut self.been).chain(&mut self.ahead).for_each(next);
        let mut open = self.open.clone();
        open.iter_mut().for_each(next);
        if let Some(p) = open.filter(|p| self.open.as_ref() != Some(p)) {
            self.show_chat(&p);
            self.mention.focus = self.is_chat(&p);
        }
        self.been.dedup();
        self.ahead.dedup();
        self.spots.retain(|w, p| self.homes.1.get(p) == Some(w));
        self.panes.retain(|p, _| self.homes.1.contains_key(p));
        self.lines.retain(|p, _| self.homes.1.contains_key(real(p)));
        self.carded.retain(|p, _| self.homes.1.contains_key(real(p)));
        self.decks.retain(|p, _| self.homes.1.contains_key(p));
    }

    fn arrange(&mut self) {
        let chats: Vec<&String> = self.model.projects.iter().flat_map(|p| &p.chats).map(|c| &c.panel).collect();
        if chats.is_empty() {
            // With none at all, Welcome is where to begin.
            if self.model.theme.is_some() && !self.open.as_ref().is_some_and(|o| is_page(o)) {
                self.tabs.clear();
                (self.been, self.ahead) = Default::default();
                self.show_chat(WELCOME);
            }
            return;
        }
        let is = |p: &String| chats.contains(&p) || is_page(p);
        // The question asked on Welcome has its chat.
        if let Some(p) = self.model.answered.as_ref().filter(|p| chats.contains(p)).cloned() {
            self.model.answered = None;
            self.ask.done();
            return self.open(&p);
        }
        if let Some(p) = self.going.as_ref().filter(|p| chats.contains(p)).cloned() {
            self.going = None;
            return self.open(&p);
        }
        self.tabs.retain(is);
        // One made a chat's sub-window elsewhere has no tab of its own any more.
        let heads: Vec<String> = self.tabs.iter().map(|t| self.head(t).to_string()).collect();
        self.tabs.clear();
        for h in heads {
            if !self.tabs.contains(&h) {
                self.tabs.push(h);
            }
        }
        // A part that left its window: what stays there keeps the tab.
        if let Some((gone, stays, keeps)) = self.loose.clone() {
            if !is(&gone) || !is(&stays) {
                self.loose = None;
            } else if !self.together(&gone, &stays) {
                self.loose = None;
                let (own, rest) = (self.head(&gone).to_string(), self.head(&stays).to_string());
                let at = self.tabs.iter().position(|t| *t == own).unwrap_or(self.tabs.len());
                if !self.tabs.contains(&rest) {
                    self.tabs.insert(at, rest);
                }
                if !keeps {
                    self.tabs.retain(|t| *t != own);
                } else if !self.tabs.contains(&own) {
                    self.tabs.push(own);
                }
            }
        }
        self.been.retain(is);
        self.ahead.retain(is);
        self.prefs.subs_folded.retain(|p| is(p));
        self.terms.retain(|p, _| is(p) || p.starts_with("setup-"));
        self.prefs.boards.retain(|p, _| is(p));
        self.prefs.web_zoom.retain(|p, _| is(p));
        self.boards.retain(is);
        self.web.keep(|p| is(&p.to_string()));
        // The window asked for a moment ago: shown now that it is there.
        let new = self.coming.as_ref().and_then(|(s, had)| self.model.projects.iter().find(|p| p.id == *s)?.chats.iter().find(|c| !had.contains(&c.panel)));
        if let Some(p) = new.map(|c| c.panel.clone()) {
            self.coming = None;
            if let Some(url) = self.web.bound.take() {
                self.acts.push(Act::Quiet(json!({ "t": "panel_url", "panel": p, "url": url })));
            }
            self.open(&p);
            if std::mem::take(&mut self.making) && self.is_chat(&p) {
                self.open_gear(&p, None);
            }
            return;
        }
        if self.open.as_ref().is_none_or(|o| !is(o)) {
            // A sub-window closed leaves its chat.
            let first = self.model.projects.iter().flat_map(|p| &p.chats).find(|c| c.listed()).map_or(chats[0], |c| &c.panel);
            let next = self.over.as_ref().filter(|p| is(p)).or(self.next_tab()).unwrap_or(first).clone();
            let next = self.base(&next).to_string();
            self.show_chat(&next);
        }
        // A terminal or a browser is in no list, so its tab is always there: beside its project's chats, or with
        // no chat to go to it by, beside any.
        let here = self.open.as_ref().and_then(|o| self.project_of(o)).map(|p| p.id.clone());
        for p in &self.model.projects {
            if here.as_ref() == Some(&p.id) || !p.chats.iter().any(Entry::listed) {
                for c in p.chats.iter().filter(|c| c.kind != Kind::Chat && c.under.is_none() && c.leads()) {
                    if !self.tabs.contains(&c.panel) {
                        self.tabs.push(c.panel.clone());
                    }
                }
            }
        }
    }

    /// A page's says who draws it.
    pub fn icon_of(&self, c: &Entry) -> crate::look::Icon {
        match self.web.by(&c.panel) {
            Some((by, _)) if c.kind == Kind::Browser => if by { icons::ZAP } else { icons::COMPASS },
            _ => c.icon(),
        }
    }

    /// A document's page, in the system's browser.
    pub fn show_doc(&self, id: &str, html: &str) -> std::io::Result<()> {
        // The name is the daemon's, but it becomes a path here.
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(std::io::Error::other("id"));
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::outside(html);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = self.home.join("cpui-docs");
            crate::sys::fs::create_dir_all(&dir)?;
            let file = dir.join(format!("{id}.html"));
            crate::sys::fs::write(&file, html)?;
            crate::chat::open_with_system(&file.to_string_lossy());
        }
        Ok(())
    }

    /// A document's text as a file under the name it is to be saved by, to be copied from there.
    pub fn doc_file(&self, id: &str, name: &str, html: &str) -> std::io::Result<std::path::PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(std::io::Error::other("id"));
        }
        // A browser's own store is too small for it.
        let home = if crate::sys::WEB { crate::sys::temp_dir() } else { self.home.clone() };
        let dir = home.join("cpui-docs").join(format!("{id}.save"));
        crate::sys::fs::create_dir_all(&dir)?;
        let file = dir.join(name);
        crate::sys::fs::write(&file, html)?;
        Ok(file)
    }

    /// Notes that a part leaves its window, for its tab; one that stays there.
    fn loosen(&mut self, panel: &str, keeps: bool) -> Option<String> {
        let stays = self.model.splits.get(&self.entry(panel)?.window)?.panels().into_iter().find(|p| *p != panel)?.to_string();
        if self.away.is_none() {
            self.loose = Some((panel.into(), stays.clone(), keeps));
        }
        Some(stays)
    }

    fn act(&mut self, ui: &mut Ui<'_>, act: Act) {
        match act {
            Act::Send(v) => match &self.away {
                Some(_) => drop(ui.toast(tr!("還沒連上 daemon，這次沒有送出")).key("away")),
                None => {
                    let panel = v["panel"].as_str().unwrap_or_default();
                    if let Some(n) = letting_in(&v, panel) {
                        self.letting.entry(panel.into()).or_default().push_back(n);
                        self.letters.entry(real(panel).into()).or_default().push_back(Letter { to: panel.into(), id: v["key"].as_u64().unwrap_or(0), came: None });
                    }
                    let v = crate::settings::settled(&self.model, &mut self.saving, v);
                    self.send(v);
                }
            },
            Act::Update(s) => {
                if let Some(d) = &self.daemon {
                    d.tell(s);
                }
            }
            Act::Quiet(v) => {
                if self.away.is_none() {
                    self.send(v);
                }
            }
            Act::Create(session, kind, from) => {
                self.making = kind == "workspace";
                self.coming = Some((session.clone(), self.model.projects.iter().flat_map(|p| &p.chats).map(|c| c.panel.clone()).collect()));
                self.act(ui, Act::Send(json!({ "t": "window_create", "session": session, "kind": kind, "from": from })));
            }
            Act::Open(p) => self.open(&p),
            Act::Tab(lead) => {
                // The one in use has it already.
                let to = self.open.clone().filter(|o| self.together(o, &lead)).unwrap_or_else(|| self.last_in(&lead));
                self.open(&to);
            }
            Act::Use(p) => {
                if self.open.as_ref().is_some_and(|o| self.together(o, &p)) {
                    self.show_chat(&p);
                    self.mention.focus = self.is_chat(&p);
                }
            }
            Act::Split { panel, row, kind } => {
                let Some(s) = self.project_of(&panel).map(|p| p.id.clone()) else { return };
                self.making = kind == "workspace";
                self.coming = Some((s, self.model.projects.iter().flat_map(|p| &p.chats).map(|c| c.panel.clone()).collect()));
                self.act(ui, Act::Send(json!({ "t": "panel_split", "panel": panel, "dir": if row { "row" } else { "column" }, "kind": kind })));
            }
            Act::Drawer(tab) => {
                if tab == Some(Tab::Set) {
                    if let Some(p) = self.open.clone() {
                        return self.open_gear(&p, None);
                    }
                }
                if tab == Some(Tab::Map) {
                    self.mat.clear();
                    self.mat.map = Default::default();
                }
                self.materials = tab;
            }
            Act::Off(p) => {
                let Some(next) = self.loosen(&p, false) else { return };
                if self.open.as_ref().is_some_and(|o| self.base(o) == p) {
                    self.open(&next);
                }
                self.act(ui, Act::Send(json!({ "t": "panel_to_window", "panel": p, "window": null })));
            }
            Act::Out { panel, into } => {
                self.loosen(&panel, true);
                self.act(ui, Act::Send(json!({ "t": "panel_to_window", "panel": panel, "window": into })));
            }
            Act::Swap(panel, with) => self.act(ui, Act::Send(json!({ "t": "panel_move", "panel": panel, "target": with, "side": "center" }))),
            Act::Join { panel, beside, side } => {
                let Some(into) = self.entry(&beside).map(|e| e.window.clone()) else { return };
                let all = self.entry(&panel).and_then(|e| self.model.splits.get(&e.window)).map_or(vec![panel.clone()], |n| n.panels().into_iter().map(str::to_string).collect());
                let one = all.len() == 1;
                for p in all {
                    self.act(ui, Act::Send(json!({ "t": "panel_to_window", "panel": p, "window": into })));
                }
                if one {
                    self.act(ui, Act::Send(json!({ "t": "panel_move", "panel": panel, "target": beside, "side": side })));
                }
            }
            Act::Reorder { panel, by, after } => {
                let (panel, by) = (self.head(&panel).to_string(), self.head(&by).to_string());
                if panel != by && self.tabs.contains(&by) {
                    self.tabs.retain(|t| *t != panel);
                    let at = self.tabs.iter().position(|t| *t == by).unwrap_or(0) + usize::from(after);
                    self.tabs.insert(at, panel);
                }
            }
            Act::PutAway(p) => {
                self.tabs.retain(|x| *x != p);
                if self.open.as_ref().is_some_and(|o| self.head(o) == p) {
                    match self.next_tab().cloned() {
                        Some(next) => self.open(&next),
                        // The last one stays: there is always a chat to look at.
                        None => self.tabs.push(p),
                    }
                }
            }
            Act::Back if self.set.project.is_some() => self.set.project = None,
            Act::Back => {
                if let Some(p) = self.been.pop() {
                    self.ahead.extend(self.open.clone());
                    self.show_chat(&p);
                }
            }
            Act::Forward => {
                if let Some(p) = self.ahead.pop() {
                    self.been.extend(self.open.clone());
                    self.show_chat(&p);
                }
            }
            Act::Archive { panel, upto } => {
                if !self.model.chats.contains_key(&panel) {
                    self.open(&panel);
                }
                self.recaps.asking = Some(crate::recaps::Asking { panel, upto, shown: false });
                ui.request_repaint();
            }
            Act::Recap { panel, id, at } => self.read_recap(ui, crate::recaps::Of::Chat(panel), id, at),
            Act::Know(key) => self.show_known(key),
            Act::Propose { panel, msg, by, item } => self.propose(ui, panel, msg, &by, *item),
            Act::Say(s) => drop(ui.toast(s)),
            Act::Saved(s, all) => {
                if all {
                    self.mat.done_picking();
                }
                ui.toast(s);
            }
            Act::NotYet(what) => drop(ui.toast(tr!("「{what}」在 CPUI 版還沒接上")).key("not yet")),
            Act::Settings(page) => self.open_settings(ui, page),
            Act::Changes { panel, id } => {
                // The latest looked at are kept, and no more: they may be big.
                if !self.model.sides.contains_key(&id) {
                    self.model.sides.clear();
                    self.act(ui, Act::Quiet(json!({ "t": "changes_read", "panel": panel, "id": id })));
                }
                self.changes = Some(crate::changes::Looking { id, ..Default::default() });
                ui.open_dialog("changes");
            }
            Act::Read(what) => {
                self.set.extras.reading = Some(what);
                ui.open_dialog("reading");
                ui.request_repaint();
            }
            Act::AgentSettings(panel, member) => {
                self.open_gear(&panel, Some(member.map_or(Spot::Add, Spot::Agent)));
            }
            Act::Latest { panel, member } => {
                self.find.latest = Some((panel, member, false));
                ui.request_repaint();
            }
            Act::ChatSettings(panel) => self.open_gear(&panel, None),
            Act::ProjectSettings(id) => self.open_project(id),
            Act::Rename { panel, id, name } => {
                self.renaming = Renaming { panel, chat: None, id, name };
                ui.open_dialog("rename");
            }
            Act::RenameAgent { panel, id, name } => {
                self.renaming = Renaming { panel: false, chat: Some(panel), id, name };
                ui.open_dialog("rename");
            }
            Act::Sure { title, text, yes, then } => {
                self.sure = (title, text, yes, then);
                ui.open_dialog("sure");
            }
            Act::Rewind(to) => {
                // One for several goes back to the box for everyone, wherever it was chosen.
                let to = to.and_then(|(panel, msg)| {
                    let m = self.model.chats.get(real(&panel))?.messages.iter().find(|m| m.id == msg)?;
                    let (at, text) = self.box_of(real(&panel), m);
                    Some((at, msg, text))
                });
                // What the box held comes back, unless another message of the same chat is next.
                if let Some((panel, _)) = self.rewinding.take() {
                    if to.as_ref().is_none_or(|t| t.0 != panel) {
                        self.drafts.insert(panel.clone(), self.held.take().unwrap_or_default());
                    }
                    if to.is_none() {
                        self.to_box(&panel);
                    }
                }
                let Some((panel, msg, text)) = to else { return };
                self.to_box(&panel);
                let Some(m) = self.model.chats.get(real(&panel)).and_then(|c| c.messages.iter().find(|m| m.id == msg)) else { return };
                let again = Draft { text, files: m.files.clone(), spells: m.spells.clone(), skill: m.skill.clone(), doubts: vec![], refs: m.refs.clone(), asks: m.asks.iter().filter(|a| *a != "redo").cloned().collect() };
                let was = self.drafts.insert(panel.clone(), again);
                self.held.get_or_insert_with(|| was.unwrap_or_default());
                self.rewinding = Some((panel, msg));
            }
            Act::Thread(id) => {
                self.materials = Some(Tab::Threads);
                self.mat.show(Thing::Thread(id));
            }
            Act::Quote { panel, seq, who, text, doubt } => {
                self.to_box(&panel);
                let d = self.drafts.entry(panel).or_default();
                if doubt && !d.doubts.contains(&seq) {
                    d.doubts.push(seq);
                }
                let d = &mut d.text;
                if !d.trim().is_empty() {
                    d.truncate(d.trim_end().len());
                    d.push_str("\n\n");
                }
                d.push_str(&format!("> ↩#{seq} {who}\n"));
                // Enough of a long one to know it by.
                let text = if text.chars().count() > 300 { text.chars().take(299).chain(['…']).collect() } else { text };
                text.lines().for_each(|l| d.push_str(&format!("> {l}\n")));
            }
            Act::QuoteDoc { project, id, text } => {
                // The chat open, else the one it is under or was written in.
                let own = self.model.projects.iter().find(|p| p.id == project).and_then(|p| p.docs.iter().find(|d| d.id == id)?.chat.clone());
                let open = self.open.as_ref().map(|o| self.head(o).to_string());
                let card = open.into_iter().chain(own).find_map(|c| {
                    let chat = self.model.chats.get(&c)?;
                    let m = chat.messages.iter().rev().find(|m| m.doc == id)?;
                    Some((m.seq, crate::chat::said_by(chat, m), c))
                });
                let Some((seq, who, panel)) = card else {
                    return self.act(ui, Act::Say(tr!("這份文件不在這個聊天裡，沒辦法回覆它").into()));
                };
                self.act(ui, Act::Quote { panel: panel.clone(), seq, who, text, doubt: false });
                self.open(&panel);
            }
            Act::Marked(panel) => {
                self.to_box(&panel);
                self.open(&panel);
            }
            Act::MarkAgain(path) => self.mark_again(&path),
            Act::MarkSeek(panel) => self.mark_seek(&panel),
            Act::Discuss { panel, msg, quote } => {
                if self.open.as_ref() == Some(&panel) {
                    self.materials = Some(Tab::Threads);
                    self.mat.clear();
                    self.mat.about = Some((msg, quote));
                }
            }
            Act::Doc { panel, id } => {
                if !crate::web::there() {
                    return self.act(ui, Act::DocOutside { panel, id });
                }
                if self.open.as_ref() == Some(&panel) {
                    self.materials = self.materials.filter(|t| !matches!(t, Tab::Map | Tab::Set)).or(Some(Tab::Docs));
                    self.mat.show(Thing::Doc(id));
                }
            }
            Act::Picture { panel, path } => if self.open.as_ref() == Some(&panel) {
                self.materials = self.materials.filter(|t| !matches!(t, Tab::Map | Tab::Set)).or(Some(Tab::Docs));
                self.mat.show(Thing::Sent(path));
            }
            Act::DocWindow { panel, id } => {
                let Some(p) = self.project_of(&panel) else { return };
                if let Some(c) = p.chats.iter().find(|c| c.doc() == Some(id.as_str())) {
                    let to = c.panel.clone();
                    return self.open(&to);
                }
                self.coming = Some((p.id.clone(), self.model.projects.iter().flat_map(|p| &p.chats).map(|c| c.panel.clone()).collect()));
                self.act(ui, Act::Send(json!({ "t": "doc_open_window", "panel": panel, "doc": id })));
            }
            Act::DocOutside { panel, id } => {
                let Some(p) = self.project_of(&panel).map(|p| p.id.clone()) else { return };
                self.web.outside.insert(id.clone());
                self.act(ui, Act::Send(json!({ "t": "doc_get", "session": p, "doc": id })));
            }
            Act::DocSave { panel, id, name } => {
                let Some(p) = self.project_of(&panel).map(|p| p.id.clone()) else { return };
                if self.away.is_none() {
                    self.web.saving.insert(id.clone(), name);
                }
                self.act(ui, Act::Send(json!({ "t": "doc_get", "session": p, "doc": id })));
            }
            Act::FileSave { panel, path } => {
                let from = crate::remote::at(&self.root_of(&panel), &path);
                self.media.save(ui, from);
            }
            Act::Page(url) => {
                self.go_page(ui, &url);
            }
            Act::DocBy { id, webkit } => self.doc_by(ui, &id, webkit),
            Act::WebKit(r) => self.webkit_done(ui, r),
            Act::File { panel, path } => {
                // Looked at, never run: only kinds that a viewer opens.
                const SEEN: [&str; 16] = ["md", "txt", "log", "csv", "json", "pdf", "png", "jpg", "jpeg", "gif", "webp", "svg", "mp4", "webm", "mp3", "wav"];
                let file = crate::remote::at(&self.root_of(&panel), &path);
                let kind = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if crate::sys::WEB {
                    // Another kind is downloaded, which runs nothing either.
                    #[cfg(target_arch = "wasm32")]
                    self.take_out(file, SEEN.contains(&kind.as_str()));
                } else if !SEEN.contains(&kind.as_str()) {
                    ui.toast(tr!("這種檔案不從這裡打開：{path}"));
                } else {
                    let far = self.far.is_some();
                    self.soon(ui.waker(), far, move || match crate::remote::ready(&file) {
                        Err(why) => Some(Act::Say(why)),
                        Ok(()) if !file.is_file() => Some(Act::Say(tr!("檔案不在了：{path}"))),
                        Ok(()) => {
                            crate::chat::open_with_system(&file.to_string_lossy());
                            None
                        }
                    });
                }
            }
            Act::Attach { panel, path } => {
                let files = &mut self.drafts.entry(panel).or_default().files;
                if !files.contains(&path) {
                    files.push(path);
                }
            }
            Act::Materials(tab) => self.materials = Some(tab),
            Act::Quoted { panel, what } => match what {
                crate::quote::What::File(path) => self.act(ui, Act::Attach { panel, path }),
                crate::quote::What::Ref(r) => {
                    self.to_box(&panel);
                    let d = self.drafts.entry(panel).or_default();
                    let same = |x: &Value| ["kind", "id", "item"].iter().all(|k| x[*k] == r[*k]);
                    if !d.refs.iter().any(same) {
                        d.refs.push(r);
                    }
                }
            },
            Act::PollForm => {
                self.poll = PollForm { options: vec![String::new(); 2], ..Default::default() };
                ui.open_dialog("poll");
            }
        }
    }

    pub fn lights_width(&self, ui: &Ui<'_>) -> f32 {
        if self.bare { 82.0 } else { ui.title_bar_insets().left.max(8.0) }
    }

    /// The buttons macOS and other desktops draw, where nothing else does.
    pub fn lights(&self, ui: &mut Ui<'_>) {
        let width = self.lights_width(ui);
        if !self.bare {
            ui.row().w(width).children(|_| {});
            return;
        }
        ui.row().w(width).h(BAR).pl(16).gap(8).children(|ui| {
            let over = ui.local("lights", || false);
            let mut any = false;
            for (i, (color, name)) in [(0xff5f57, tr!("關閉")), (0xfebc2e, tr!("最小化")), (0x28c840, tr!("最大化或還原"))].into_iter().enumerate() {
                let r = ui.key(i, |ui| {
                    let area = ui.canvas(12, 12).aria_role(cpui::accesskit::Role::Button).aria_label(name).focusable();
                    area.paint(|p| {
                        let ink = cpui::Color::hex(0).alpha(0.6);
                        p.rounded(cpui::Rect { x: 0.0, y: 0.0, w: 12.0, h: 12.0 }, 6.0, cpui::Color::hex(color));
                        if over {
                            match i {
                                0 => {
                                    p.line((4.0, 4.0), (8.0, 8.0), 1.2, ink);
                                    p.line((8.0, 4.0), (4.0, 8.0), 1.2, ink);
                                }
                                n => {
                                    p.line((3.5, 6.0), (8.5, 6.0), 1.2, ink);
                                    if n == 2 {
                                        p.line((6.0, 3.5), (6.0, 8.5), 1.2, ink);
                                    }
                                }
                            }
                        }
                    })
                });
                any |= r.hovered();
                if r.clicked() {
                    match i {
                        0 => ui.request_close(),
                        1 => ui.minimize_window(),
                        _ => {
                            let max = ui.window_maximized();
                            ui.set_window_maximized(!max);
                        }
                    }
                }
            }
            ui.local_mut("lights", || false, |o| *o = any);
        });
    }

    fn dialogs(&mut self, ui: &mut Ui<'_>) {
        ui.dialog("rename").title(tr!("重新命名")).children(|ui| {
            let enter = ui.text_input(&mut self.renaming.name).autofocus().submitted();
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                if ui.button(tr!("取消")).ghost().clicked() {
                    ui.close_dialog("rename");
                }
                let name = self.renaming.name.trim().to_string();
                if (ui.button(tr!("改名")).primary().disabled(name.is_empty()).clicked() || enter) && !name.is_empty() {
                    let id = &self.renaming.id;
                    self.acts.push(Act::Send(match (&self.renaming.chat, self.renaming.panel) {
                        (Some(chat), _) => json!({ "t": "ws_rename_agent", "panel": chat, "member": id, "alias": name }),
                        (None, true) => json!({ "t": "panel_rename", "panel": id, "name": name }),
                        (None, false) => json!({ "t": "session_rename", "session": id, "name": name }),
                    }));
                    ui.close_dialog("rename");
                }
            });
        });
        self.poll_form(ui);
        self.browse_dialog(ui);
        self.webkit_dialog(ui);
        self.split_keys(ui);
        self.find_keys(ui);
        self.settings(ui);
        self.reading(ui);
        self.changes(ui);
        self.setup(ui);
        self.token_dialog(ui);
        self.server_dialog(ui);
        self.archive_dialog(ui);
        self.know_dialogs(ui);
        self.wiki_reader(ui);
        self.recap_reader(ui);
        // Last, so over all the others: any of them may ask it.
        let (title, text, yes, then) = &self.sure;
        if ui.alert_dialog("sure", title).description(text).cancel(tr!("取消")).confirm(yes).danger().confirmed() {
            // Messages put back are gone to.
            let all = then.as_array().map_or(std::slice::from_ref(then), Vec::as_slice);
            self.going = all.iter().find(|m| m["t"] == "recap_restore").and_then(|m| m["panel"].as_str()).map(str::to_string);
            match then {
                Value::Array(all) => self.acts.extend(all.iter().cloned().map(Act::Send)),
                one => self.acts.push(Act::Send(one.clone())),
            }
        }
    }

    fn poll_form(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let f = &mut self.poll;
        ui.dialog("poll").title(tr!("發起投票")).children(|ui| {
            ui.text(tr!("每個 agent 都會選一個並附理由。全部投完才公開誰選了什麼。")).text_size(12.5).text_color(l.dim);
            ui.text(tr!("標題")).text_size(12.5).text_color(l.fg2);
            ui.text_input(&mut f.question).placeholder(tr!("例如：下一步先做哪個？")).autofocus();
            ui.text(tr!("描述（可不填）")).text_size(12.5).text_color(l.fg2);
            ui.text_input(&mut f.description).placeholder(tr!("背景、限制、希望大家考慮什麼…")).multiline(3);
            ui.text(tr!("選項")).text_size(12.5).text_color(l.fg2);
            let (mut gone, many) = (None, f.options.len() > 2);
            for (i, o) in f.options.iter_mut().enumerate() {
                ui.key(i, |ui| {
                    let letter = (b'A' + i as u8) as char;
                    ui.row().w_fill().gap(10).children(|ui| {
                        ui.row().w(12).children(|ui| drop(ui.text(letter).font_bold().text_size(12.5)));
                        ui.text_input(o).placeholder(tr!("選項 {letter}"));
                        if many && tool(ui, icons::CLOSE, &tr!("刪除選項 {letter}"), false).clicked() {
                            gone = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = gone {
                f.options.remove(i);
            }
            if f.options.len() < 8 && ui.button(tr!("加選項")).icon(icons::ADD).ghost().small().clicked() {
                f.options.push(String::new());
            }
            let options: Vec<&str> = f.options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).collect();
            ui.row().w_fill().justify_end().children(|ui| {
                let ready = !f.question.trim().is_empty() && options.len() >= 2;
                if ui.button(tr!("發起投票")).primary().disabled(!ready).clicked() {
                    if let Some(p) = &self.open {
                        self.acts.push(Act::Send(json!({ "t": "poll_create", "panel": p, "question": f.question.trim(), "description": f.description.trim(), "options": options })));
                    }
                    ui.close_dialog("poll");
                }
            });
        });
    }

    fn main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().overflow_hidden().children(|ui| {
            // Over whatever is open, a page of Home's too.
            if let Some(id) = self.set.project.clone() {
                self.bar(ui, None);
                return self.project_page(ui, &id);
            }
            // Home's pages have no tabs.
            if let Some(page) = self.open.clone().filter(|o| is_page(o)) {
                self.bar(ui, None);
                return if self.far_first(ui) { () } else { self.home_page(ui, &page) };
            }
            self.panes(ui);
        });
        self.carried(ui);
        crate::quote::carried(ui);
    }
}

impl Window {
    /// A chat, a terminal or a page, in all the room there is for it.
    pub fn pane(&mut self, ui: &mut Ui<'_>, panel: Option<String>) {
        match panel {
            Some(p) if self.is_terminal(&p) => self.terminal(ui, &p),
            Some(p) if !self.is_chat(&p) => self.browser(ui, &p),
            Some(p) if self.model.chats.contains_key(&p) => {
                let room = ui.available_width();
                let beside = self.beside_materials(&p, room);
                // As wide as the room there is, whatever is in it: a row that cuts off asks for no width
                // (a column that does still asks for it), and what is in it has it set. Else something
                // wide in the chat pushes the materials, and the buttons over it, out of the window.
                ui.row().fill().overflow_hidden().items_stretch().children(|ui| ui.stack().w(room).h_fill().children(|ui| {
                    ui.column().fill().pr(beside).children(|ui| {
                        if self.model.chats[&p].mode.parallel && self.model.chats[&p].members.iter().any(|m| !m.passing()) {
                            self.deck(ui, &p);
                        } else if !self.model.chats[&p].begun() {
                            let l = look(ui);
                            self.not_begun(ui, &p, l);
                        } else {
                            self.log(ui, &p);
                        }
                        self.composer(ui, &p);
                    });
                    self.materials(ui, &p);
                }));
            }
            open => {
                ui.column().fill().center().children(|ui| match open {
                    Some(_) => drop(ui.spinner()),
                    None => drop(ui.text(tr!("從左邊選一個聊天，或在專案旁按 ＋ 開一個")).muted()),
                });
            }
        }
    }
}

pub fn shut(kind: Kind) -> &'static str {
    match kind {
        Kind::Chat => tr!("關閉這個聊天"),
        Kind::Terminal => tr!("關閉這個終端"),
        Kind::Browser => tr!("關閉這個分頁"),
    }
}

/// A key of the window's own, by its name.
pub fn shortcut(name: &str) -> Shortcut {
    Shortcut::parse(name).expect("a key")
}

/// The menu of the ＋ beside the tabs: what to open, by a click or by its
/// letter; from a chat, as a window or as one of its sub-windows.
pub fn kinds(ui: &mut Ui<'_>, plus: &Response, acts: &mut Vec<Act>, prefs: &mut Prefs, session: &str, chat: Option<String>) {
    let (l, th) = (look(ui), ui.theme());
    let mut menu = th;
    // Its edges are twice the spacing.
    (menu.spacing, menu.row_height, menu.radius_sm, menu.font_size, menu.font_size_sm) = (2.5, 34.0, 7.0, 13.5, 12.0);
    ui.with_theme(menu, |ui| {
        ui.popover(plus).w(220).children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                let was = prefs.sub;
                if chat.is_some() {
                    if ui.take_key(cpui::Key::Tab) {
                        prefs.sub = !prefs.sub;
                    }
                    ui.row().w_fill().p(3).mb(2).gap(2).rounded(8).bg(th.foreground.alpha(0.05)).children(|ui| {
                        for (name, sub) in [("Window", false), ("Sub-window", true)] {
                            ui.key(name, |ui| {
                                let on = prefs.sub == sub;
                                let half = ui.row().w_fill().h(24).center().rounded(6).when(on, |r| r.bg(th.foreground.alpha(0.10)));
                                let (_, r) = half.children_with_response(|ui| drop(ui.text(name).text_size(12.5).text_color(if on { th.foreground } else { l.dim })));
                                if r.clicked() {
                                    prefs.sub = sub;
                                }
                            });
                        }
                    });
                } else {
                    ui.menu_label(tr!("新 window"));
                }
                let under = chat.filter(|_| prefs.sub);
                let changed = prefs.sub != was;
                if let Some(kind) = crate::split::choose(ui, prefs, under.is_none(), changed) {
                    acts.push(Act::Create(session.into(), kind, under));
                    ui.close_popover();
                }
            });
        });
    });
}

/// What a new tab can be.
pub fn new_window(ui: &mut Ui<'_>, acts: &mut Vec<Act>, session: &str) {
    ui.menu_label(tr!("新 window"));
    if ui.menu_item(tr!("終端")).icon(icons::TERMINAL.thick(16.0)).clicked() {
        acts.push(Act::Create(session.into(), "terminal", None));
    }
    if ui.menu_item(tr!("群聊")).icon(icons::CHAT.thick(16.0)).clicked() {
        acts.push(Act::Create(session.into(), "workspace", None));
    }
    if crate::web::kit() && ui.menu_item(tr!("瀏覽器")).icon(icons::PAGE.thick(16.0)).clicked() {
        acts.push(Act::Create(session.into(), "browser", None));
    }
}

impl App for Window {
    fn close_requested(&mut self, _: cpui::Window) -> bool {
        let go = self.boards_rest();
        self.closing = !go && self.leaving.is_some();
        if let Some(w) = &self.waker {
            w.wake();
        }
        go
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        #[cfg(target_arch = "wasm32")]
        crate::look::refresh_fonts(ui, &self.prefs.font, &self.prefs.mono);
        if self.daemon.is_none() && !self.home.as_os_str().is_empty() {
            self.daemon = Some(Daemon::join(self.home.clone(), ui.waker()));
            self.waker = Some(ui.waker());
            self.boards_left();
        }
        self.looks();
        self.media.news(ui);
        self.acts.extend(self.later.1.try_iter());
        self.hosts_news(ui);
        self.term_keys(ui);
        self.take_in(ui);
        self.send_held();
        self.take_docs(ui);
        self.web_news(ui);
        self.web_steps(ui);
        self.board_news(ui);
        self.know_news(ui);
        // The daemon keeps the choice for every window; here it is for the next start.
        if let Some(l) = &self.model.lang {
            self.prefs.lang.clone_from(l);
        }
        if crate::i18n::choose(&self.prefs.lang) || !self.spoken {
            self.spoken = true;
            ui.set_locale(cpui::Locale::for_language(crate::i18n::code()).unwrap_or_else(cpui::Locale::en));
        }
        if let Some(t) = &self.model.theme {
            self.prefs.theme = crate::look::chosen(t.as_deref()).into();
        }
        if self.themed != self.prefs.theme {
            self.themed = self.prefs.theme.clone();
            let [light, dark] = crate::look::pair(crate::look::chosen(Some(&self.themed)));
            ui.set_themes(crate::look::theme(light), crate::look::theme(dark));
            // One theme always is both, whatever the system.
            ui.set_appearance(Appearance::System);
        }
        let was = self.prefs.zoom;
        if [Shortcut::command('='), Shortcut::command('+'), Shortcut::command('=').shift(), Shortcut::command('+').shift()].iter().any(|&s| ui.shortcut_pressed(s)) {
            self.prefs.zoom = step(was, true);
        }
        if ui.shortcut_pressed(Shortcut::command('-')) {
            self.prefs.zoom = step(was, false);
        }
        if ui.shortcut_pressed(Shortcut::command('0')) {
            self.prefs.zoom = 1.0;
        }
        if self.prefs.zoom != was {
            ui.toast(tr!("縮放 {:.0}%", self.prefs.zoom * 100.0)).key("zoom");
        }
        if ui.zoom() != self.prefs.zoom {
            ui.set_zoom(self.prefs.zoom);
        }
        if ui.shortcut_pressed(Shortcut::command(',')) && !ui.is_dialog_open("settings") {
            self.acts.push(Act::Settings(Page::General));
        }
        // A browser tells the sign that Shift makes of it.
        if ui.shortcut_pressed(Shortcut::command(',').shift()) || crate::sys::WEB && ui.shortcut_pressed(Shortcut::command('<').shift()) {
            if let Some(p) = self.open.clone().map(|o| self.base(&o).to_string()).filter(|p| self.is_chat(p) && !is_page(p)) {
                if self.materials == Some(Tab::Set) && self.set.project.is_none() {
                    self.materials = None;
                } else {
                    self.open_gear(&p, None);
                }
            }
        }
        if ui.shortcut_pressed(Shortcut::command('b').shift()) {
            self.prefs.side_open = !self.prefs.side_open;
        }
        // Softer at its start than the app's, which is most of the way
        // there within three frames; the chat goes along.
        self.hears(ui);
        self.sight = ui.animate_with("side", if self.prefs.side_open { 1.0 } else { 0.0 }, crate::look::slide());
        ui.stack().fill().children(|ui| {
            // The panes borrow the window one after the other.
            let sight = self.sight;
            // As narrow as its row of buttons: none of them is cut off.
            let least = (self.lights_width(ui) + 200.0).max(220.0);
            let mut side = self.prefs.side.max(least);
            let me = std::cell::RefCell::new(&mut *self);
            ui.resizable(&mut side).min(least).max(440).unfolded(sight).first(|ui| me.borrow_mut().sidebar(ui)).second(|ui| me.borrow_mut().main(ui));
            self.prefs.side = side;
            self.corner(ui);
            self.update_card(ui);
            self.releases(ui);
        });
        if let Some(p) = self.open.clone().filter(|p| self.model.chats.contains_key(p)) {
            self.board(ui, &p);
        }
        self.dialogs(ui);
        self.media_over(ui);
        self.web_rest();
        self.marks_rest(ui);
        self.set.fields.sweep(&mut self.acts);
        self.model.books.sweep();
        for a in std::mem::take(&mut self.acts) {
            if !matches!(a, Act::Quiet(_)) {
                // What it changed is drawn at once.
                ui.request_repaint();
            }
            self.act(ui, a);
        }
        // Once the hand lets go of an edge, not at each step of it.
        if self.prefs != self.saved && !ui.input().down && !self.home.as_os_str().is_empty() && self.unsaved.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            let put = serde_json::to_vec_pretty(&self.prefs).map_err(std::io::Error::other).and_then(|b| keep(&self.home.join("cpui.json"), &b));
            match put {
                Ok(()) => (self.saved, self.unsaved) = (self.prefs.clone(), None),
                Err(e) => {
                    if self.unsaved.replace(Instant::now()).is_none() {
                        ui.toast(tr!("設定沒有存好：{e}")).key("prefs");
                    }
                    ui.request_repaint_after(Duration::from_secs(6));
                }
            }
        }
        if self.closing {
            if self.boards_rest() {
                ui.quit();
            } else if self.leaving.is_none() {
                self.closing = false;
            }
            ui.request_repaint_after(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::chat::{rows, Row};
    use crate::model::Msg;
    use cpui::Key;
    use cpui_test::{Harness, Role, Setup};

    fn msg(id: &str, seq: u64, from: &str, kind: &str, text: &str) -> Value {
        json!({ "id": id, "seq": seq, "from": from, "kind": kind, "text": text, "name": "Bash", "summary": "ls", "result": "ok", "ended": 1 })
    }

    /// A picture to look at, when they are drawn anew: they aren't kept with the code.
    fn picture(h: &mut Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    #[test]
    fn a_chat_says_its_newest_number_and_how_many_wait_to_be_archived() {
        let mut h = window((35001..35011).map(|i| msg(&i.to_string(), i, if i % 2 == 0 { "a" } else { "you" }, "text", "hi")).collect());
        let c = h.app.model.chats.get_mut("p").unwrap();
        (c.first, c.older) = (Some(31001), 4000);
        h.settle();
        h.app.open_gear("p", None);
        h.settle();
        picture(&mut h, "gear-come-to");
        assert!(h.find(Role::Label, "最新 #35010 · 4,010 則未封存").is_some());
        // Nothing said since the last was put away.
        h.app.model.chats.get_mut("p").unwrap().first = Some(35011);
        h.settle();
        assert!(h.find(Role::Label, "都封存了").is_some());
    }

    #[test]
    fn an_agent_is_given_another_name_from_its_menu() {
        let mut h = window(vec![msg("1", 1, "a", "text", "hi")]);
        h.app.acts.push(Act::RenameAgent { panel: "p".into(), id: "a".into(), name: "claude".into() });
        h.settle();
        h.type_text("審查員");
        h.settle();
        h.click(Role::Button, "改名");
        h.settle();
        let m = &sent(&h, "ws_rename_agent")[0];
        assert!(m["panel"] == "p" && m["member"] == "a" && m["alias"].as_str().unwrap().contains("審查員"), "{m}");
    }

    #[test]
    fn a_form_half_filled_is_so_when_scrolled_back_to() {
        let form = include_str!("openui_cases.txt").trim().split("\n\n").nth(3).unwrap();
        let mut all = vec![msg("x", 1, "a", "text", &format!("```openui\n{form}\n```"))];
        all.extend((2..30).map(|i| msg(&i.to_string(), i, "you", "text", &"line\n\n".repeat(8))));
        let mut h = window(all);
        h.settle();
        let to = |h: &mut Harness<Window>, d: f32| for _ in 0..30 {
            h.scroll_at((600.0, 300.0), 0.0, d);
            h.settle();
        };
        let there = |h: &Harness<Window>| shows(h, "測試回報");
        to(&mut h, -3000.0);
        assert!(there(&h));
        let field = h.all(Role::TextInput).into_iter().map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((field.x + 20.0, field.y + field.h / 2.0));
        h.type_text("half");
        h.settle();
        to(&mut h, 3000.0);
        assert!(!there(&h));
        to(&mut h, -3000.0);
        assert!(there(&h));
        h.click(Role::Button, "預覽回覆");
        h.settle();
        assert!(sent(&h, "ws_send")[0]["text"].as_str().unwrap().starts_with("@claude 名稱: half\n"));
    }

    fn asks(options: &str) -> Value {
        msg("x", 1, "a", "text", &format!("```openui\nroot = Ask(\"Survey\",[a])\na = Question(\"Test\",\"Choose\",[{options}],true)\n```"))
    }

    fn talk(messages: Value) -> Value {
        json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude" }], "messages": messages } })
    }

    #[test]
    fn a_card_written_anew_is_filled_in_anew() {
        for options in ["\"A\"", "\"A\",\"C\""] {
            let mut h = window(vec![asks("\"A\",\"B\"")]);
            h.settle();
            h.click(Role::Button, "B");
            h.settle();
            h.app.got(talk(json!([asks(options)])));
            h.settle();
            h.click(Role::Button, "A");
            h.settle();
            h.click(Role::Button, "送出回答");
            h.settle();
            assert_eq!(sent(&h, "ws_send")[0]["text"], "@claude Test: A", "{options}");
        }
    }

    #[test]
    fn a_card_answered_or_with_nothing_filled_in_keeps_nothing() {
        let form = include_str!("openui_cases.txt").trim().split("\n\n").nth(3).unwrap();
        let mut h = window(vec![msg("1", 1, "a", "text", "```openui\nroot = Card(\"Title\",[Text(\"body\")])\n```"), msg("2", 2, "a", "text", &format!("```openui\n{form}\n```"))]);
        h.settle();
        assert!(h.app.cards.is_empty());
        let card = asks("\"A\",\"B\"");
        let mut h = window(vec![card.clone()]);
        h.settle();
        h.click(Role::Button, "B");
        h.settle();
        assert!(!h.app.cards.is_empty());
        let mut reply = msg("y", 2, "you", "text", "@claude Test: B");
        reply["reply_to"] = json!({ "msg": "x", "from": "a" });
        h.app.got(talk(json!([card, reply])));
        h.settle();
        assert!(shows(&h, "✓ Test: B") && h.app.cards.is_empty());
    }

    #[test]
    fn openui_in_chat() {
        let examples = include_str!("openui_cases.txt");
        let mut count = 0;
        for (i, source) in examples.trim().split("\n\n").enumerate() {
            count += 1;
            let text = format!("```openui\n{source}\n```");
            let mut h = window(vec![msg("x", 1, "a", "text", &text)]);
            h.resize(1100, 1600);
            h.settle();
            assert!(sent(&h, "ws_send").is_empty());
            let (button, answer) = match i {
                0 => ("✋ 認領", "✋ 認領：試用操作"),
                1 => ("互動卡片", "互動卡片"),
                2 => ("選擇 完整", "完整"),
                3 => ("預覽回覆", "名稱: "),
                4 => {
                    h.click(Role::Button, "正常");
                    h.click(Role::Button, "切換");
                    h.settle();
                    ("送出回答", "顯示: 正常\n操作: 切換")
                }
                5 => ("模擬同意", "✓ 模擬同意"),
                _ => {
                    for tab in ["折線圖", "圓餅圖", "長條圖"] {
                        h.click(Role::Button, tab);
                        h.settle();
                    }
                    assert!(sent(&h, "ws_send").is_empty());
                    continue;
                }
            };
            h.click(Role::Button, button);
            h.settle();
            let messages = sent(&h, "ws_send");
            assert_eq!(messages.len(), 1, "{i}");
            let m = &messages[0];
            assert_eq!(m["panel"], "p");
            assert_eq!(m["reply_to"], "x");
            assert!(m["text"].as_str().unwrap().starts_with(&format!("@claude {answer}")), "{m}");
        }
        assert_eq!(count, 7);
    }

    #[test]
    fn a_card_is_drawn_as_it_is_written() {
        let part = |text: &str, streaming: bool| {
            let mut m = msg("x", 1, "a", "text", text);
            m["streaming"] = json!(streaming);
            m
        };
        let mut h = window(vec![part("看看：\n\n```", true)]);
        let whole = "看看：\n\n```openui\nroot = Choices(\"哪個？\",[\"甲乙\",\"丙丁\"])\n```";
        for (i, _) in whole.char_indices().skip(8) {
            h.app.got(talk(json!([part(&whole[..i], true)])));
            h.advance(Duration::from_millis(40));
            assert!(h.find(Role::Button, "複製").is_none(), "its source showed at {}", &whole[..i]);
        }
        assert!(shows(&h, "哪個？"));
        // Not to be answered till it is whole.
        h.click(Role::Button, "甲乙");
        assert!(sent(&h, "ws_send").is_empty());
        h.app.got(talk(json!([part(whole, false)])));
        h.settle();
        h.click(Role::Button, "甲乙");
        h.settle();
        h.click(Role::Button, "丙丁");
        h.settle();
        assert_eq!(sent(&h, "ws_send").len(), 1);
        // Another block of code is one from its first word.
        h.app.got(talk(json!([part("```rust\nfn a", true)])));
        h.advance(Duration::from_millis(40));
        assert!(h.find(Role::Button, "複製").is_some());
    }

    #[test]
    fn a_long_card_folds_once_the_human_goes_on() {
        let table = msg("x", 1, "a", "text", "```openui\nroot = Table([\"名稱\"],[[\"一\"],[\"二\"],[\"三\"]])\n```");
        let mut h = window(vec![table.clone()]);
        h.settle();
        // How many rows is said only by one folded.
        let there = |h: &Harness<Window>| !shows(h, "3 列");
        assert!(there(&h));
        h.app.got(talk(json!([table, msg("y", 2, "you", "text", "好")])));
        h.settle();
        assert!(!there(&h));
        let head = h.find(Role::Label, "3 列").unwrap().rect();
        h.click_at((head.x + 5.0, head.y + 5.0));
        h.settle();
        assert!(there(&h));
    }

    /// Every kind of card, to look at.
    #[test]
    fn cards_to_look_at() {
        for (i, source) in include_str!("openui_cases.txt").trim().split("\n\n").enumerate() {
            let mut h = window(vec![msg("x", 1, "a", "text", &format!("```openui\n{source}\n```"))]);
            h.app.model.theme = Some(Some(if i % 2 == 0 { "default-dark" } else { "claude-dark" }.into()));
            h.resize(900, if i == 0 { 1100 } else { 760 });
            h.settle();
            picture(&mut h, &format!("card-{i}"));
            if i == 6 {
                for (tab, to) in [("折線圖", "line"), ("圓餅圖", "pie")] {
                    h.click(Role::Button, tab);
                    h.settle();
                    picture(&mut h, &format!("card-{to}"));
                }
            }
        }
    }

    #[test]
    fn openui_only_agents_and_no_repeat_after_reply() {
        let t = "```openui\nroot = Choices(\"Pick\",[\"hello\"])\n```";
        let mut h = window(vec![msg("x", 1, "you", "text", t)]);
        h.settle();
        assert!(h.find(Role::Button, "hello").is_none());
        let mut r = msg("r", 2, "you", "text", "@claude hello");
        r["reply_to"] = json!({"msg":"x","from":"a"});
        let mut h = window(vec![msg("x", 1, "a", "text", t), r]);
        h.settle();
        assert!(!shows(&h, "✓ hello"), "the button says so");
        h.click(Role::Button, "hello");
        assert!(sent(&h, "ws_send").is_empty());
    }
    fn window(messages: Vec<Value>) -> Harness<Window> {
        let mut w = Window::new(PathBuf::new(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": messages } }));
        w.away = None;
        w.open = Some("p".into());
        w.tabs = vec!["p".into()];
        Harness::with(Setup::new().size(1100, 700).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w)
    }

    /// The chat p with a terminal under it, and a terminal by itself.
    fn with_sub(sub: bool) -> Value {
        let mut windows = vec![json!({ "id": "w", "root": { "panel": "p" } }), json!({ "id": "x", "root": { "panel": "alone" } })];
        if sub {
            windows.push(json!({ "id": "y", "root": { "panel": "under" } }));
        }
        json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" }, "alone": { "kind": "terminal", "title": "alone", "from": "gone" }, "under": { "kind": "terminal", "title": "under", "from": "p" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": windows }] } })
    }

    #[test]
    fn a_change_of_daemons_is_told_and_answered() {
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        let note = |phase: &str| crate::update::Note { phase: phase.into(), from: "1.2.0".into(), ..Default::default() };
        h.app.update = Some(crate::update::Note { busy: Some(vec!["dev：@claude 在工作".into(), "終端 server：node 在跑".into()]), going: true, ..note("waiting") });
        h.settle();
        picture(&mut h, "update-waiting");
        assert!(h.find(Role::Label, "dev：@claude 在工作").is_some());
        h.click(Role::Button, "現在換");
        h.click(Role::Button, "稍後");
        h.app.update = Some(note("starting"));
        h.settle();
        assert!(h.find(Role::Button, "現在換").is_none(), "too late to say");
        h.app.update = Some(crate::update::Note { error: "The daemon ended at once (exit status: 1)\ncannot read this".into(), ..note("restored") });
        h.settle();
        picture(&mut h, "update-restored");
        h.click(Role::Button, "再試一次");
        h.click(Role::Button, "知道了");
        h.app.update = Some(crate::update::Note { shut: true, ..note("later") });
        h.settle();
        assert!(h.find(Role::Button, "知道了").is_none(), "nothing to go on with meanwhile");
        h.click(Role::Button, "繼續更新");
    }

    /// JOIN: a folder whose daemon is of an earlier release, a program running in its terminal;
    /// RECURSION_DAEMON and RECURSION_UPDATER: this release's.
    #[test]
    #[ignore = "needs an old daemon (scripts/updater-smoke.mjs)"]
    fn changes_its_daemon() {
        let home = PathBuf::from(std::env::var_os("JOIN").expect("JOIN"));
        let version = || serde_json::from_slice::<Value>(&crate::sys::fs::read(home.join("daemon.json")).unwrap_or_default()).unwrap_or_default()["version"].as_str().unwrap_or_default().to_string();
        let old = version();
        assert_ne!(old, crate::update::RELEASE);
        let mut h = Harness::with(Setup::new().size(1100, 700), Window::new(home.clone(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Harness<Window>) -> bool| {
            for _ in 0..400 {
                h.frame();
                if f(h) {
                    return;
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(50));
            }
            panic!("{what}: {:?}, away {:?}", h.app.update, h.app.away);
        };
        until(&mut h, "waits", &|h| h.app.update.as_ref().is_some_and(|n| n.phase == "waiting" && n.busy.as_ref().is_some_and(|b| !b.is_empty())));
        println!("{:?}", h.app.update);
        // Used as ever meanwhile.
        until(&mut h, "joined to the old one", &|h| h.app.away.is_none() && !h.app.model.projects.is_empty());
        assert_eq!(version(), old);
        h.settle();
        h.click(Role::Button, "現在換");
        until(&mut h, "the old one goes", &|h| h.app.away.is_some());
        until(&mut h, "joined to the new one", &|h| h.app.away.is_none() && h.app.update.is_none());
        assert_eq!(version(), crate::update::RELEASE);
        h.settle();
        assert!(h.find(Role::Button, "現在換").is_none());
    }

    #[test]
    fn a_newer_release_is_told_and_got() {
        use crate::update::Fresh;
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        h.app.model.apply(json!({ "t": "daemon_info", "version": "1.2.0", "protocol": 31, "pid": 1, "home": "/h", "exe": "/e", "started": 1 }));
        h.app.fresh.set(Fresh::There("9.0.0".into()));
        h.settle();
        assert!(h.find(Role::Label, "新版 9.0.0 可以更新了").is_some());
        h.click(Role::Button, "稍後");
        h.settle();
        assert!(h.find(Role::Label, "新版 9.0.0 可以更新了").is_none(), "put off");
        h.app.fresh.hushed = None;
        h.settle();
        h.click(Role::Button, "查看");
        h.settle();
        assert!(h.find(Role::Button, "更新並重開").is_some());
        h.app.fresh.set(Fresh::Coming { version: "9.0.0".into(), got: 30 << 20, total: Some(90 << 20), placing: false });
        h.settle();
        picture(&mut h, "release-coming");
        assert!(h.find(Role::Button, "更新並重開").is_none());
        // Refused, it can be tried again.
        h.app.fresh.set(Fresh::Failed { why: "The update's signature isn't right".into(), version: Some("9.0.0".into()) });
        h.settle();
        assert!(h.find(Role::Button, "更新並重開").is_some());
        h.app.fresh.set(Fresh::Latest);
        h.settle();
        assert!(h.find(Role::Button, "檢查更新").is_some());
    }

    #[test]
    fn a_chat_is_drawn_by_the_frame_its_messages_come_in() {
        let mut w = Window::new(PathBuf::new(), true);
        w.away = None;
        let mut h = Harness::with(Setup::new().size(1100, 700).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w);
        h.settle();
        h.app.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        h.app.follow();
        h.frame();
        h.frame();
        h.frame();
        assert_eq!(h.app.open.as_deref(), Some("p"));
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": [msg("1", 1, "you", "text", "KEEP ME")] } }));
        h.frame();
        assert!(h.find(Role::Label, "KEEP ME").is_some());
    }

    /// Run from within an installed trial app (scripts/update-trial/mac_button.py), with a newer release in its feed.
    #[test]
    #[ignore = "needs an installed trial app"]
    fn updates_itself_by_its_button() {
        let home = PathBuf::from(std::env::var_os("RECURSION_HOME").expect("RECURSION_HOME"));
        let mut h = Harness::with(Setup::new().size(1100, 700), Window::new(home, true));
        let until = |h: &mut Harness<Window>, name: &str| {
            for _ in 0..200 {
                h.advance(crate::sys::time::Duration::from_millis(50));
                if h.find(Role::Button, name).is_some() {
                    return h.click(Role::Button, name);
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(50));
            }
            panic!("no {name}: {:?}", h.app.fresh.now());
        };
        until(&mut h, "查看");
        until(&mut h, "更新並重開");
        for _ in 0..1200 {
            h.frame();
            let now = h.app.fresh.now();
            assert!(!matches!(now, crate::update::Fresh::Failed { .. }), "{now:?}");
            if now == crate::update::Fresh::Placed {
                h.frame();
                println!("placed, and opened again");
                return;
            }
            crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(50));
        }
        panic!("{:?}", h.app.fresh.now());
    }

    #[test]
    fn a_sub_window_goes_with_its_chat() {
        let mut h = window(vec![]);
        h.app.model.apply(with_sub(true));
        h.settle();
        let under = |h: &Harness<Window>| h.find(Role::Label, "under").is_some();
        assert!(under(&h), "beside its chat's tab");
        assert!(h.find(Role::Label, "alone").is_none(), "the sidebar lists chats alone");
        h.app.follow();
        h.settle();
        assert_eq!(h.app.tabs, ["p", "alone"], "a window of its own has its tab");
        assert!(h.find(Role::Label, "alone").is_some());
        assert_eq!(h.app.head("under"), "p");
        assert_eq!(h.app.head("alone"), "alone");
        h.app.open("under");
        h.settle();
        assert_eq!(h.app.tabs, ["p", "alone"], "no tab of its own");
        assert!(under(&h));
        h.app.open("alone");
        h.settle();
        assert!(!under(&h));
        // Closed, it leaves its chat, not the tab opened last.
        h.app.open("under");
        h.app.model.apply(with_sub(false));
        h.app.follow();
        assert_eq!(h.app.open.as_deref(), Some("p"));
        assert_eq!(h.app.tabs, ["p", "alone"]);
        // Its ✕ closes it for good: put away, there would be no way back to it.
        h.settle();
        h.click(Role::Button, "關閉 alone");
        h.frame();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "panel_close", "panel": "alone" }));
        // Begun anew, a chat is shown first, though a terminal comes before it.
        let mut w = Window::new(PathBuf::new(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "t": { "kind": "terminal" }, "p": { "kind": "workspace" }, "u": { "kind": "terminal" }, "o": { "kind": "terminal" }, "q": { "kind": "workspace" } }, "sessions": [{ "id": "s", "windows": [{ "id": "1", "root": { "panel": "t" } }, { "id": "2", "root": { "panel": "p" } }] }, { "id": "bare", "windows": [{ "id": "3", "root": { "panel": "u" } }] }, { "id": "other", "windows": [{ "id": "4", "root": { "panel": "o" } }, { "id": "5", "root": { "panel": "q" } }] }] } }));
        w.follow();
        assert_eq!((w.open.as_deref(), &w.tabs), (Some("p"), &["p", "t", "u"].map(String::from).to_vec()));
    }

    #[test]
    fn the_tabs_are_those_of_the_project_on_screen() {
        let mut h = window(vec![]);
        // Chats still loading turn a mark without end.
        let draw = |h: &mut Harness<Window>| (0..4).for_each(|_| drop(h.frame()));
        let own = |id: &str, panel: &str| json!({ "id": id, "root": { "panel": panel } });
        h.app.got(json!({ "t": "state", "state": { "panels": { "a": { "kind": "workspace", "title": "dev" }, "b": { "kind": "workspace", "title": "review" }, "c": { "kind": "workspace", "title": "homework" }, "u": { "kind": "terminal", "title": "loose" } }, "sessions": [{ "id": "s", "name": "one", "windows": [own("1", "a"), own("2", "b")] }, { "id": "o", "name": "other", "windows": [own("3", "c")] }, { "id": "bare", "name": "bare", "windows": [own("4", "u")] }] } }));
        for p in ["a", "b", "c"] {
            h.app.open(p);
        }
        h.app.follow();
        draw(&mut h);
        let off = |h: &Harness<Window>, t: &str| h.find(Role::Button, &format!("收起 {t}")).is_some();
        assert_eq!((off(&h, "dev"), off(&h, "review"), off(&h, "homework")), (false, false, true));
        assert!(h.find(Role::Button, "關閉 loose").is_some(), "in no list: its tab is the only way to it");
        h.app.open("a");
        draw(&mut h);
        assert_eq!((off(&h, "dev"), off(&h, "review"), off(&h, "homework")), (true, true, false), "those opened are kept");
        // Taken off, it gives way to one of its own project, though another's was opened later.
        h.click(Role::Button, "收起 dev");
        draw(&mut h);
        assert_eq!(h.app.open.as_deref(), Some("b"));
        h.click(Role::Button, "收起 review");
        draw(&mut h);
        assert_ne!(h.app.open.as_deref(), Some("b"));
    }

    #[test]
    fn what_the_pointer_is_on_is_what_enter_opens() {
        for (over, keys, kind) in [(None, 0, "terminal"), (Some("群聊"), 0, "workspace"), (Some("群聊"), 1, "terminal")] {
            let mut h = window(vec![]);
            h.settle();
            h.click(Role::Button, "新 window");
            h.settle();
            if let Some(name) = over {
                h.hover(Role::MenuItem, name);
                h.advance(crate::sys::time::Duration::from_millis(400));
                h.settle();
                picture(&mut h, "plus-pointed");
            }
            // The arrows go on from there, whatever the pointer rests on.
            for _ in 0..keys {
                h.key(Key::Up);
                h.advance(crate::sys::time::Duration::from_millis(100));
            }
            h.key(Key::Enter);
            h.settle();
            let made = h.app.sent.borrow().iter().filter(|m| m["t"] == "window_create").map(|m| m["kind"].clone()).collect::<Vec<_>>();
            assert_eq!(made, [json!(kind)], "{over:?} {keys}");
        }
    }

    #[test]
    fn the_plus_opens_by_a_letter_beside_or_under_the_chat() {
        let mut h = window(vec![]);
        h.settle();
        let made = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["t"] == "window_create").cloned().collect::<Vec<_>>();
        h.click(Role::Button, "新 window");
        h.settle();
        assert!(h.find(Role::MenuItem, "群聊").is_some());
        h.key(Key::Tab);
        h.settle();
        assert!(h.app.prefs.sub && h.find(Role::MenuItem, "群聊").is_none(), "no chat under a chat");
        h.shortcut(shortcut("g"));
        assert!(made(&h).is_empty());
        h.shortcut(shortcut("t"));
        h.settle();
        assert_eq!(made(&h), [json!({ "t": "window_create", "session": "s", "kind": "terminal", "from": "p" })]);
        assert!(h.find(Role::MenuItem, "終端").is_none(), "closed");
        // As it was left; then back by a click.
        h.click(Role::Button, "新 window");
        h.settle();
        h.click(Role::Label, "Window");
        h.settle();
        h.key(Key::Down);
        h.key(Key::Enter);
        h.settle();
        assert_eq!(made(&h)[1], json!({ "t": "window_create", "session": "s", "kind": "workspace", "from": null }));
        h.click(Role::Button, "新 window");
        h.settle();
        h.key(Key::Enter);
        h.settle();
        assert_eq!(made(&h)[2]["kind"], "workspace", "the kind opened last");
    }

    /// With a daemon of its own (JOIN: its home).
    #[test]
    #[ignore]
    fn subs() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        crate::term::fonts(&mut fonts, "");
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        let mut h = Harness::with(Setup::new().size(1280, 820).scale(2.0).fonts(fonts).theme(theme), Window::new(home.into(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            for _ in 0..1000 {
                h.frame();
                if f(&h.app) {
                    return;
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
            }
            panic!("{what}: {:?}", h.app.model.error);
        };
        until(&mut h, "projects", &|w| w.open.is_some());
        let p = std::env::var("PANEL").unwrap();
        h.app.open(&p);
        until(&mut h, "chat open", &|w| w.model.chats.contains_key(&p));
        h.settle();
        h.click(Role::Button, "新 window");
        h.settle();
        h.assert_snapshot("plus");
        h.key(Key::Tab);
        h.settle();
        h.assert_snapshot("plus-sub");
        h.shortcut(shortcut("t"));
        until(&mut h, "a terminal", &|w| w.open.as_ref().is_some_and(|o| w.is_terminal(o)));
        let sub = h.app.open.clone().unwrap();
        assert_eq!(h.app.head(&sub), p);
        crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(1200));
        h.settle();
        h.assert_snapshot("sub");
        let title = format!("關閉 {}", h.app.title_of(&sub));
        h.click(Role::Button, &title);
        until(&mut h, "closed", &|w| w.open.as_ref() == Some(&p));
        h.settle();
        assert!(h.find(Role::Button, &title).is_none());
    }

    #[test]
    fn a_chat_let_go_of_comes_back_shorter() {
        let mut h = window(vec![msg("1", 1, "a", "text", "first"), msg("2", 2, "you", "text", "second")]);
        h.settle();
        h.app.recent = ["p", "b", "c", "d"].map(String::from).to_vec();
        h.app.show_chat("e");
        assert!(!h.app.model.chats.contains_key("p"));
        h.app.show_chat("p");
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": [] } }));
        h.settle();
        assert!(!shows(&h, "first"));
    }

    #[test]
    fn what_waits_for_an_agent_can_be_taken_back() {
        let mut h = window(vec![msg("1", 1, "you", "text", "first"), msg("2", 2, "you", "text", "@claude waits"), msg("3", 3, "you", "text", "too")]);
        h.settle();
        assert!(shows(&h, "@claude waits") && h.find(Role::Button, "撤回").is_none());
        let round = |waiting: Value| json!({ "t": "ws_round", "panel": "p", "active": true, "waiting": waiting });
        h.app.got(round(json!([{ "msgs": ["2"], "on": ["a"] }, { "msgs": ["3", "gone"], "on": ["a"] }])));
        h.settle();
        picture(&mut h, "queue");
        assert!(shows(&h, "2 則排隊中，等 @claude"));
        assert_eq!(h.app.lines["p"].1.len(), 1, "not among what was said");
        assert_eq!((h.all(Role::Button).iter().filter(|b| b.name() == Some("撤回")).count(), h.all(Role::Button).iter().filter(|b| b.name() == Some("打斷並送出")).count()), (2, 1));
        h.type_text("new");
        let first = h.all(Role::Button).iter().find(|b| b.name() == Some("撤回")).unwrap().rect();
        h.click_at((first.x + first.w / 2.0, first.y + first.h / 2.0));
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_unqueue", "panel": "p", "msg": "2" }));
        let mut back = msg("2", 2, "you", "text", "@claude waits");
        back["files"] = json!(["/a.png"]);
        h.app.got(json!({ "t": "ws_msg_removed", "panel": "p", "id": "2" }));
        h.app.got(json!({ "t": "ws_unqueued", "panel": "p", "msg": back }));
        h.app.got(round(json!([{ "msgs": ["3"], "on": ["a"] }])));
        h.settle();
        assert_eq!((h.app.drafts["p"].text.as_str(), h.app.drafts["p"].files.len()), ("@claude waits\n\nnew", 1));
        assert!(shows(&h, "1 則排隊中，等 @claude"));
        h.click(Role::Button, "打斷並送出");
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_send_now", "panel": "p" }));
        // Taken by its agent, it is one of the chat's.
        h.app.got(round(json!([])));
        h.settle();
        assert!(shows(&h, "too") && h.find(Role::Button, "撤回").is_none());
    }

    #[test]
    fn what_the_master_asked_stands_folded_in_its_turn_with_what_was_done_for_it() {
        let of = |id: &str, seq: u64, from: &str, kind: &str, text: &str, more: Value| {
            let mut m = msg(id, seq, from, kind, text);
            more.as_object().unwrap().iter().for_each(|(k, v)| m[k] = v.clone());
            m
        };
        let told = json!({ "ask": "3" });
        let m: Vec<Msg> = [
            msg("1", 1, "you", "text", "go"),
            of("2", 2, "a", "text", "I ask b", json!({ "turn": true })),
            of("3", 3, "a", "inquiry", "look at x", json!({ "whom": "b", "state": "waiting" })),
            of("4", 4, "b", "tool", "", json!({ "ask": "3", "turn": true })),
            of("5", 5, "b", "text", "x is wrong", told),
            of("6", 6, "b", "error", "no net", json!({})),
            msg("7", 7, "system", "run", ""),
            of("8", 8, "a", "text", "b says x is wrong", json!({ "turn": true })),
        ].into_iter().map(|v| serde_json::from_value(v).unwrap()).collect();
        let waiting: Vec<crate::model::Waiting> = serde_json::from_value(json!([{ "msgs": ["3"], "on": ["b"] }])).unwrap();
        let out = [Row::Text { at: 0, head: true }, Row::Text { at: 1, head: true }, Row::Text { at: 7, head: false }, Row::Asked(2), Row::End(7), Row::Name(5), Row::Note(5)];
        assert_eq!(rows(&m, false, &Default::default(), &waiting), out);
        assert_eq!(rows(&m, true, &Default::default(), &waiting), out);
    }

    #[test]
    fn what_was_asked_says_which_files_and_whom_it_waits_for() {
        let mut q = msg("3", 3, "a", "inquiry", "fix it");
        q["ended"] = Value::Null;
        (q["whom"], q["state"], q["may"], q["waits"]) = (json!("b"), json!("waiting"), json!(["src/cart"]), json!(["a"]));
        let state = |q: &Value| json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude" }, { "id": "b", "alias": "codex" }], "messages": [msg("1", 1, "you", "text", "go"), q] } });
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        h.app.got(state(&q));
        h.settle();
        assert!(shows(&h, "可改 src/cart") && shows(&h, "等 @claude 改完"));
        picture(&mut h, "asked-files");
        (q["waits"], q["needs"], q["why"]) = (json!([]), json!(["src/price.js"]), json!("the total reads it"));
        h.app.got(state(&q));
        h.settle();
        assert!(shows(&h, "想多改 src/price.js") && !shows(&h, "等 @claude 改完"));
    }

    #[test]
    fn a_list_whose_steps_others_are_at_waits_for_them_and_is_not_stopped() {
        let at = |mut m: Value, ts: u64| { m["ts"] = json!(ts); m };
        let mut q = at(msg("3", 3, "a", "inquiry", "look"), 30);
        q["whom"] = json!("b");
        q["state"] = json!("answering");
        let mut list = at(msg("2", 2, "a", "todo", ""), 20);
        list["title"] = json!("研究");
        list["todos"] = json!([{ "id": 1, "text": "分派", "state": "done" }, { "id": 2, "text": "整理", "state": "todo" }]);
        let state = |q: &Value, list: &Value, status: &str| json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": status }, { "id": "b", "alias": "codex" }], "messages": [at(msg("1", 1, "you", "text", "go"), 10), list, q] } });
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        h.app.got(state(&q, &list, "idle"));
        h.settle();
        assert!(h.find(Role::Button, "研究 1 / 2 · 等 @codex").is_some());
        q["state"] = json!("answered");
        list["going"] = json!(true);
        h.app.got(state(&q, &list, "thinking"));
        h.settle();
        assert!(h.find(Role::Button, "研究 1 / 2").is_some(), "it goes on");
        // At something else the human said, it isn't.
        list["going"] = json!(false);
        h.app.got(state(&q, &list, "thinking"));
        let chat = &h.app.model.chats["p"];
        assert!(!chat.goes_on(chat.messages.iter().find(|m| m.kind == "todo").unwrap()));
        h.app.got(state(&q, &list, "idle"));
        h.settle();
        assert!(h.find(Role::Button, "研究 1 / 2 · 已停止").is_some());
    }

    #[test]
    fn a_list_that_waits_for_what_runs_in_the_background_is_not_stopped() {
        let list = |id: &str, seq: u64, title: &str, going: bool, on: bool| json!({ "id": id, "seq": seq, "ts": seq * 10, "from": "a", "kind": "todo", "turn": true, "going": going, "bg_on": on, "title": title, "todos": [{ "id": 1, "text": "合併", "state": "done" }, { "id": 2, "text": "打包", "state": "doing" }] });
        let state = |bg: Value, status: &str, going: bool| { let bg_on = status == "idle" && bg != json!([]); json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": status, "bg_tasks": bg }], "messages": [msg("1", 1, "you", "text", "發"), list("2", 2, "舊的", false, false), msg("3", 3, "you", "text", "再發"), list("4", 4, "發版", going, bg_on), msg("5", 5, "a", "text", "打包中，好了跟你說")] } }) };
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        h.app.got(state(json!([{ "id": "t", "kind": "local_bash", "description": "build" }]), "idle", false));
        h.settle();
        h.get(Role::Button, "發版 1 / 2 · 背景執行中");
        h.get(Role::Button, "舊的 1 / 2 · 已停止");
        picture(&mut h, "todo-background");
        // It wakes, and is at the same list.
        let mut woken = state(json!([]), "thinking", true);
        let mut next = msg("6", 6, "a", "text", "打包好了");
        next["turn"] = json!(true);
        woken["ws"]["messages"].as_array_mut().unwrap().push(next);
        h.app.got(woken);
        h.settle();
        h.get(Role::Button, "發版 1 / 2");
        h.app.got(state(json!([]), "idle", false));
        h.settle();
        h.get(Role::Button, "發版 1 / 2 · 已停止");
    }

    #[test]
    fn what_runs_in_the_background_is_told_with_how_long_it_has() {
        let now = crate::look::now();
        let task = |id: &str, what: &str, since: u64| json!({ "id": id, "kind": "local_bash", "description": what, "since": since });
        let agent = |id: &str, status: &str, bg: Value| json!({ "id": id, "alias": id, "kind": "claude", "status": status, "bg_tasks": bg });
        let state = |all: Value| json!({ "t": "ws_state", "panel": "p", "ws": { "members": all, "messages": [msg("1", 1, "you", "text", "跑測試")] } });
        let at = |h: &Harness<Window>, t: &str| h.all(Role::Label).iter().find(|e| e.name().is_some_and(|n| n.starts_with(t))).map(|e| e.rect());
        let has = |h: &Harness<Window>, t: &str| h.all(Role::Label).iter().filter(|e| e.name().is_some_and(|n| n.contains(t))).count();
        let mut h = window(vec![msg("1", 1, "you", "text", "跑測試")]);
        // Each on a line of its own; several are not named, and it is the first that tells how long.
        h.app.got(state(json!([agent("claude", "idle", json!([task("u", "", 0), task("v", "打包", now), task("t", "跑視窗測試", now - 192_000)])), agent("codex", "idle", json!([task("w", "編譯", now)]))])));
        h.settle();
        let (one, two) = (at(&h, "@claude 背景執行中").unwrap(), at(&h, "@codex 背景：編譯").unwrap());
        assert!(two.y - one.y > 20.0 && at(&h, "· 3 分 1").is_some() && has(&h, "打包") == 0);
        picture(&mut h, "background");
        // In a turn too: on the same line. Another who has nothing there is on the next.
        h.app.got(state(json!([agent("claude", "thinking", json!([task("t", "跑視窗測試", now - 40_000)])), agent("codex", "thinking", json!([]))])));
        h.settle();
        let (on, back, other) = (at(&h, "@claude 思考中…").unwrap(), at(&h, "· 背景：跑視窗測試").unwrap(), at(&h, "@codex 思考中…").unwrap());
        assert!((on.y - back.y).abs() < 2.0 && back.x > on.right() && other.y > on.y + 20.0, "{on:?} {back:?} {other:?}");
        assert_eq!(has(&h, "esc 全部停止"), 1);
        picture(&mut h, "background_turn");
        // A long name leaves room for the time; how to stop is said there, if nobody else is at work.
        h.app.got(state(json!([agent("claude", "thinking", json!([task("t", &"跑視窗測試".repeat(40), now - 3_700_000)]))])));
        h.settle();
        let r = at(&h, "· 1 小時 1 分").unwrap();
        assert!(r.h < 25.0 && r.right() < 1100.0 && has(&h, " · esc 全部停止") == 1, "on one line: {r:?}");
        // What the master asked another for turns where it was asked, not by the box; what that one
        // began of itself afterwards is by the box.
        let mut ask = msg("2", 2, "claude", "inquiry", "跑測試");
        ask.as_object_mut().unwrap().extend(json!({ "whom": "codex", "state": "answered", "ts": now - 60_000, "ended": now - 30_000 }).as_object().unwrap().clone());
        let did = |id: &str, seq: u64, ago: u64, ask: Value| {
            let mut m = msg(id, seq, "codex", "tool", "");
            m.as_object_mut().unwrap().extend(json!({ "ts": now - ago, "ask": ask }).as_object().unwrap().clone());
            m
        };
        let with = |ask: &Value, status: &str, bg: Value| json!({ "t": "ws_state", "panel": "p", "ws": { "master": "claude", "members": [agent("claude", "idle", json!([])), agent("codex", status, bg)], "messages": [msg("1", 1, "you", "text", "跑測試"), ask, did("3", 3, 41_000, json!("2")), did("4", 4, 20_000, Value::Null)] } });
        h.app.got(with(&ask, "idle", json!([task("t", "編譯", now - 40_000)])));
        h.settle();
        assert_eq!((has(&h, "背景執行中 · 4"), has(&h, "已回答"), has(&h, "@codex 背景")), (1, 0, 0));
        picture(&mut h, "background_asked");
        h.app.got(with(&ask, "idle", json!([task("t", "編譯", now - 10_000)])));
        h.settle();
        assert_eq!((has(&h, "已回答"), has(&h, "@codex 背景：編譯")), (1, 1));
        // Not known since when: by the box. So is what it began before what it is asked now, which waits.
        h.app.got(with(&ask, "idle", json!([task("t", "編譯", 0)])));
        h.settle();
        assert_eq!((has(&h, "已回答"), has(&h, "@codex 背景：編譯")), (1, 1));
        ask["state"] = json!("waiting");
        ask["ended"] = Value::Null;
        h.app.got(with(&ask, "thinking", json!([task("t", "編譯", now - 10_000)])));
        h.settle();
        assert_eq!((has(&h, "排隊中"), has(&h, "@codex 思考中…"), has(&h, "· 背景：編譯")), (1, 1, 1));
        // It asked to change more, and what it was asked waits again: what it began for it is by the box.
        h.app.got(with(&ask, "idle", json!([task("t", "編譯", now - 40_000)])));
        h.settle();
        assert_eq!((has(&h, "排隊中"), has(&h, "@codex 背景：編譯")), (1, 1));
        ask["state"] = json!("answering");
        h.app.got(with(&ask, "thinking", json!([])));
        h.settle();
        assert_eq!((has(&h, "回答中"), has(&h, "@codex 思考中…")), (1, 0));
        h.app.got(with(&ask, "waiting_permission", json!([])));
        h.settle();
        assert_eq!(has(&h, "@codex 等你核准…"), 1);
        h.app.got(state(json!([agent("claude", "idle", json!([]))])));
        h.settle();
        assert!(!h.all(Role::Label).iter().any(|e| e.name().is_some_and(|n| n.contains("背景"))));
    }

    #[test]
    fn woken_with_nothing_said_between_an_agent_goes_on_in_the_same_reply() {
        let of = |id: u64, from: &str, kind: &str, text: &str, more: Value| {
            let mut m = msg(&id.to_string(), id, from, kind, text);
            m["ts"] = json!(id * 1000);
            more.as_object().unwrap().iter().for_each(|(k, v)| m[k] = v.clone());
            m
        };
        let turn = || json!({ "turn": true });
        let list = json!({ "going": true, "title": "發版", "todos": [{ "id": 1, "text": "合併", "state": "done" }, { "id": 2, "text": "打包", "state": "done" }, { "id": 3, "text": "確認更新檔都在", "state": "doing" }] });
        let mut all = vec![of(1, "you", "text", "發", json!({})), of(2, "a", "tool", "", turn()), of(3, "a", "todo", "", list), of(4, "a", "text", "打包中，好了跟你說。", json!({})),
            of(5, "a", "system", "@claude 的背景工作做完了：打包", json!({})), of(6, "a", "tool", "", json!({ "turn": true, "ask": "3" })), of(7, "a", "tool", "", json!({}))];
        let read = |all: &[Value]| rows(&all.iter().map(|v| serde_json::from_value(v.clone()).unwrap()).collect::<Vec<Msg>>(), false, &Default::default(), &[]);
        let state = |all: &[Value], status: &str| json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": status }], "messages": all } });
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        // Just woken, nothing said or done yet.
        h.app.got(state(&all[..5], "thinking"));
        h.settle();
        h.get(Role::Button, "發版 2 / 3");
        all.push(of(8, "a", "text", "發好了，更新檔都在。", json!({})));
        let heads = |r: &[Row]| r.iter().filter(|r| matches!(r, Row::Name(_) | Row::Text { head: true, .. })).count();
        let out = read(&all);
        assert_eq!(heads(&out), 2, "{out:?}");
        let at = |f: &dyn Fn(&Row) -> bool| out.iter().position(f).unwrap();
        let (first, note, then, plan) = (at(&|r| matches!(r, Row::Text { at: 3, .. })), at(&|r| *r == Row::Note(4)), at(&|r| matches!(r, Row::Text { at: 7, .. })), at(&|r| matches!(r, Row::Todo { .. })));
        assert!(first < note && note < then && then < plan, "{out:?}");
        assert_eq!(out.iter().filter(|r| matches!(r, Row::End(_))).count(), 1);
        h.app.got(state(&all, "thinking"));
        h.settle();
        h.get(Role::Button, "發版 2 / 3");
        picture(&mut h, "reply-goes-on");
        // The human said something first: it is said after that.
        all.insert(5, of(5, "you", "text", "好了嗎", json!({})));
        assert_eq!(heads(&read(&all)), 4);
        // A turn for what the human said anew begins its own, as ever.
        let two = [of(1, "a", "text", "one", turn()), of(2, "you", "text", "x", json!({})), of(3, "a", "text", "two", turn())];
        assert_eq!(heads(&read(&two)), 3);
    }

    #[test]
    fn what_a_reply_took_is_of_what_is_shown_as_one() {
        let of = |id: u64, from: &str, kind: &str, more: Value| serde_json::from_value::<Msg>({ let mut m = msg(&id.to_string(), id, from, kind, "x"); more.as_object().unwrap().iter().for_each(|(k, v)| m[k] = v.clone()); m }).unwrap();
        let took = |n: u64, ask: Value| json!({ "turn": true, "ask": ask, "usage": { "input": n, "output": 0 } });
        let sum = |all: &[Msg], id: &str, w: &[crate::model::Waiting]| crate::chat::spent(all, id, w).iter().map(|u| u.input).sum::<u64>();
        let heads = |all: &[Msg], w: &[crate::model::Waiting]| rows(all, false, &Default::default(), w).iter().filter(|r| matches!(r, Row::Name(_) | Row::Text { head: true, .. })).count();
        // Said while it was at work, not handed to it yet: it goes on in the reply it had.
        let all = [of(1, "a", "text", took(1, json!(null))), of(2, "you", "text", json!({})), of(3, "a", "text", took(2, json!(null)))];
        let queued: Vec<crate::model::Waiting> = serde_json::from_value(json!([{ "msgs": ["2"], "on": ["a"] }])).unwrap();
        assert_eq!((heads(&all, &queued), sum(&all, "1", &queued)), (1, 3));
        assert_eq!((heads(&all, &[]), sum(&all, "1", &[]), sum(&all, "3", &[])), (3, 1, 2));
        // What it did for the master between two is of neither.
        let all = [of(1, "a", "text", took(1, json!(null))), of(2, "a", "text", took(4, json!("q"))), of(3, "a", "text", took(2, json!(null)))];
        assert_eq!((heads(&all, &[]), sum(&all, "1", &[]), sum(&all, "3", &[])), (2, 1, 2));
        // Of what only keeps its list too, where that is all a waking began with.
        let mut all = vec![of(1, "a", "text", took(1, json!(null))), of(2, "a", "todo", json!({ "todos": [{ "id": 1, "text": "t", "state": "doing" }] })), of(3, "a", "tool", took(2, json!("2"))), of(4, "a", "text", json!({}))];
        assert_eq!((heads(&all, &[]), sum(&all, "1", &[])), (1, 3));
        // Only the later part fetched, from its list on: that stays when it is woken.
        all.remove(0);
        all.insert(1, of(5, "a", "system", json!({})));
        all.truncate(3);
        all.push(of(6, "a", "tool", json!({})));
        let all: Vec<Msg> = std::iter::once(of(9, "you", "text", json!({}))).chain(all).collect();
        assert!(rows(&all, true, &Default::default(), &[]).iter().any(|r| matches!(r, Row::Todo { .. })));
    }

    /// Whatever order things come in, the chat is drawn, with all that was said in it once.
    #[test]
    fn a_chat_in_any_order_is_all_there_once() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut any = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        const KINDS: [&str; 16] = ["text", "text", "text", "tool", "tool", "todo", "think", "inquiry", "doc", "changes", "error", "permission", "system", "run", "poll", "knowledge"];
        for round in 0..20_000 {
            let all: Vec<Msg> = (0..2 + any(16)).map(|i| {
                let who = ["you", "system", "a", "a", "a", "b"][any(6)];
                let mut m = Msg { id: i.to_string(), seq: i as u64 + 1, ts: i as u64, from: who.into(), kind: (if who == "you" { "text" } else { KINDS[any(KINDS.len())] }).into(), ..Default::default() };
                if m.kind == "text" && any(8) > 0 || any(5) == 0 {
                    m.text = "x".into();
                }
                if who != "you" && who != "system" {
                    m.turn = any(3) == 0;
                    m.ask = (any(5) == 0 && i > 0).then(|| any(i).to_string());
                }
                if m.kind == "todo" {
                    m.todos = serde_json::from_value(json!([{ "id": 1, "text": "t", "state": "doing" }])).unwrap();
                }
                if m.kind == "think" && any(2) == 0 {
                    m.steps = serde_json::from_value(json!([{ "text": "hm", "start": i }])).unwrap();
                }
                m
            }).collect();
            let waiting: Vec<crate::model::Waiting> = (0..any(3)).map(|_| crate::model::Waiting { msgs: vec![any(all.len()).to_string()], ..Default::default() }).collect();
            let more = any(2) == 0;
            let out = rows(&all, more, &Default::default(), &waiting);
            for (i, m) in all.iter().enumerate().filter(|(_, m)| m.kind == "text" && !m.text.is_empty()) {
                let hidden = waiting.iter().any(|w| w.msgs.contains(&m.id)) || m.ask.is_some();
                let n = out.iter().filter(|r| matches!(r, Row::Text { at, .. } if *at == i)).count();
                assert_eq!(n, !hidden as usize, "round {round}, message {i}: {out:?}\n{:?}", all.iter().map(|m| (&m.from, &m.kind, m.turn, &m.ask)).collect::<Vec<_>>());
            }
            for (i, m) in all.iter().enumerate().filter(|(_, m)| m.kind == "todo" && m.from != "system") {
                let hidden = waiting.iter().any(|w| w.msgs.contains(&m.id)) || m.ask.is_some();
                let n = out.iter().filter(|r| matches!(r, Row::Todo { at, .. } if *at == i)).count();
                assert_eq!(n, !hidden as usize, "round {round}, list {i}, more {more}: {out:?}\n{:?}", all.iter().map(|m| (&m.from, &m.kind, m.turn, &m.ask)).collect::<Vec<_>>());
            }
            all.iter().for_each(|m| drop(crate::chat::spent(&all, &m.id, &waiting)));
        }
    }

    #[test]
    fn woken_more_than_once_it_goes_on_each_time() {
        let of = |id: u64, kind: &str, text: &str, turn: bool| serde_json::from_value::<Msg>({ let mut m = msg(&id.to_string(), id, "a", kind, text); m["turn"] = json!(turn); m }).unwrap();
        let all = [of(1, "text", "one", true), of(2, "system", "first is done", false), of(3, "text", "two", true), of(4, "system", "second is done", false), of(5, "text", "three", true)];
        let out = rows(&all, false, &Default::default(), &[]);
        assert_eq!(out, [Row::Text { at: 0, head: true }, Row::Note(1), Row::Text { at: 2, head: false }, Row::Note(3), Row::Text { at: 4, head: false }, Row::End(4)]);
    }

    #[test]
    fn a_master_that_stopped_goes_on_or_another_takes_over() {
        let mut card = msg("2", 2, "system", "master_stopped", "");
        (card["who"], card["why"], card["left"], card["state"]) = (json!("a"), json!("API Error: 500"), json!("待辦還有 2 步沒做完"), json!("open"));
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        let members = json!([{ "id": "a", "alias": "claude" }, { "id": "b", "alias": "codex" }, { "id": "c", "alias": "quiet", "muted": true }]);
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "members": members, "master": "a", "messages": [msg("1", 1, "you", "text", "go"), card.clone()] } }));
        h.settle();
        picture(&mut h, "master-stopped");
        assert!(shows(&h, "master @claude 停下來了") && shows(&h, "API Error: 500") && shows(&h, "待辦還有 2 步沒做完"));
        assert!(h.find(Role::Button, "換 @claude 接手").is_none() && h.find(Role::Button, "換 @quiet 接手").is_none());
        h.click(Role::Button, "讓它繼續");
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_master_again", "panel": "p", "msg": "2", "member": null }));
        h.click(Role::Button, "換 @codex 接手");
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_master_again", "panel": "p", "msg": "2", "member": "b" }));
        card["state"] = json!("moved");
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": card }));
        h.settle();
        assert!(shows(&h, "已換人接手") && h.find(Role::Button, "讓它繼續").is_none());
    }

    #[test]
    fn the_master_is_picked_in_the_list_and_what_it_asked_opens_and_stops() {
        let mut q = msg("2", 2, "a", "inquiry", "look at x.rs");
        q["whom"] = json!("b");
        q["state"] = json!("answering");
        q["ended"] = Value::Null;
        let mut said = msg("3", 3, "b", "text", "line 3 is wrong");
        said["ask"] = json!("2");
        let mut h = window(vec![msg("1", 1, "you", "text", "go")]);
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude" }, { "id": "b", "alias": "codex" }], "messages": [msg("1", 1, "you", "text", "go"), q, said] } }));
        h.settle();
        h.click(Role::Label, "everyone（2 位）");
        h.settle();
        picture(&mut h, "members");
        let flag = h.all(Role::Button).iter().filter(|e| e.name().is_some_and(|n| n.starts_with("設為 master"))).map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        // The pointer comes first: another button comes with it, and this one stays where it is.
        h.move_to((flag.x + flag.w / 2.0, flag.y + flag.h / 2.0));
        h.settle();
        h.click_at((flag.x + flag.w / 2.0, flag.y + flag.h / 2.0));
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_master", "panel": "p", "member": "a" }));
        h.app.got(json!({ "t": "ws_master", "panel": "p", "master": "a" }));
        h.key(Key::Escape);
        h.settle();
        assert!(shows(&h, "@claude（master）") && !shows(&h, "everyone（2 位）"));
        let names = |h: &Harness<Window>, t: &str| h.app.model.chats["p"].to(t).0.iter().map(|m| m.alias.clone()).collect::<Vec<_>>();
        assert_eq!((names(&h, "x"), names(&h, "@codex x"), names(&h, "@all x").len()), (vec!["claude".to_string()], vec!["codex".to_string()], 2));
        // Folded: how it stands, not what is said for it.
        assert!(shows(&h, "@claude → @codex") && !shows(&h, "line 3 is wrong"));
        h.click(Role::Button, "停止");
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_ask_cancel", "panel": "p", "msg": "2" }));
        assert!(!shows(&h, "line 3 is wrong"), "its button doesn't open it");
        h.click(Role::Label, "@claude → @codex");
        h.settle();
        picture(&mut h, "asked");
        assert!(shows(&h, "line 3 is wrong"));
    }

    #[test]
    fn tools_between_words_fold_into_one_line() {
        let m: Vec<Msg> = [msg("1", 1, "you", "text", "hi"), msg("2", 2, "a", "tool", ""), msg("3", 3, "a", "tool", ""), msg("4", 4, "a", "text", "done")].into_iter().map(|v| serde_json::from_value(v).unwrap()).collect();
        assert_eq!(rows(&m, false, &Default::default(), &[]), [Row::Text { at: 0, head: true }, Row::Text { at: 3, head: true }, Row::Tools(vec![1, 2]), Row::End(3)]);
    }

    #[test]
    fn a_document_written_twice_in_a_turn_has_one_card() {
        let doc = |id: &str, seq: u64, doc: &str| {
            let mut m = msg(id, seq, "a", "doc", "");
            (m["doc"], m["title"]) = (json!(doc), json!("Plan"));
            m
        };
        let m: Vec<Msg> = [msg("1", 1, "you", "text", "hi"), msg("2", 2, "a", "text", "done"), doc("3", 3, "d1"), doc("4", 4, "d2"), doc("5", 5, "d1")].into_iter().map(|v| serde_json::from_value(v).unwrap()).collect();
        assert_eq!(rows(&m, false, &Default::default(), &[]), [Row::Text { at: 0, head: true }, Row::Text { at: 1, head: true }, Row::Doc(3), Row::Doc(4), Row::End(1)]);
    }

    fn shows(h: &Harness<Window>, words: &str) -> bool {
        h.find(Role::Label, words).is_some()
    }

    #[test]
    fn a_thread_is_written_in_at_once_started_again_and_brought_back() {
        let mut h = sample();
        h.app.got(json!({ "t": "ws_thread", "panel": "p", "thread": { "id": "th", "num": 1, "msg": "2", "quote": "兩位 agent 各自保留上下文", "agent": "a", "fork": "f", "status": "waiting", "updated": 1, "messages": [
            { "from": "you", "text": "如果其中一位還在回覆呢？", "ts": 1_766_000_000_000u64 },
            { "from": "a", "text": "另一位照常讀得到自己的上下文，**不會**被打斷。", "ts": 1_766_000_060_000u64 }] } }));
        h.app.materials = Some(Tab::Threads);
        h.app.mat.show(Thing::Thread("th".into()));
        h.settle();
        assert!(shows(&h, "#1") && h.find(Role::Button, "返回").is_some());
        picture(&mut h, "thread-open");
        let last = |h: &Harness<Window>| h.app.sent.borrow().last().cloned().unwrap();
        // The box has the keyboard with nothing pressed.
        h.type_text("那分開呢？");
        h.key(Key::Enter);
        h.settle();
        assert_eq!(last(&h), json!({ "t": "thread_send", "panel": "p", "thread": "th", "text": "那分開呢？" }));
        h.click(Role::Button, "帶回聊天");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "thread_bring", "panel": "p", "thread": "th" }));
        // Started again from what was asked first: its words are back in the box; Escape leaves it.
        let at = h.find(Role::Label, "如果其中一位還在回覆呢？").unwrap().rect();
        let again = |h: &mut Harness<Window>| {
            h.secondary_click_at((at.x + 8.0, at.y + at.h / 2.0));
            h.settle();
            h.click(Role::MenuItem, "從這則重新開始（Rewind）");
            h.settle();
        };
        again(&mut h);
        assert!(shows(&h, "這則和之後的 2 則訊息會被刪除"));
        picture(&mut h, "thread-rewind");
        h.key(Key::Escape);
        h.settle();
        assert!(!shows(&h, "這則和之後的 2 則訊息會被刪除"));
        // The box has the keyboard again after the menu.
        again(&mut h);
        h.key(Key::Enter);
        h.settle();
        assert_eq!(last(&h), json!({ "t": "thread_rewind", "panel": "p", "thread": "th", "at": 0, "text": "如果其中一位還在回覆呢？" }));
        h.click(Role::Button, "返回");
        h.settle();
        assert!(h.find(Role::Button, "帶回聊天").is_none());
        // A new one: the same box, about the words picked.
        h.app.mat.about = Some(("2".into(), "兩位 agent".into()));
        h.settle();
        picture(&mut h, "thread-new");
        h.type_text("為什麼？");
        h.key(Key::Enter);
        h.settle();
        assert_eq!(last(&h), json!({ "t": "thread_open", "panel": "p", "msg": "2", "quote": "兩位 agent", "text": "為什麼？" }));
    }

    #[test]
    fn the_pointer_rests_on_what_a_row_is_dragged_by() {
        let mut h = sample();
        h.app.materials = Some(Tab::All);
        h.settle();
        for what in ["聊天視窗設計規格", "先做哪個？", "兩位 agent 各自保留上下文"] {
            let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some(what)).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            let at = (r.x - 36.0, r.y + r.h / 2.0 + 8.0);
            h.move_to(at);
            h.frame();
            // Its buttons come and go with it: there at every frame.
            let there = |h: &Harness<Window>| h.all(Role::Button).into_iter().filter(|e| e.name() == Some("引用到對話")).count();
            let seen: Vec<_> = (0..6).map(|_| { h.frame(); there(&h) }).collect();
            // A page opened in the browser has none.
            assert_eq!(seen, [usize::from(what != "聊天視窗設計規格"); 6], "{what}");
            picture(&mut h, "grip-under");
            // And it is what the row is dragged by.
            h.drag_at(at, (600.0, 750.0));
            h.settle();
        }
        assert_eq!(h.app.drafts["p"].refs.len(), 3);
        h.move_to((600.0, 300.0));
        h.ctx.input.file_hover = true;
        h.settle();
        picture(&mut h, "files-over");
    }

    #[test]
    fn what_a_chat_left_is_dragged_into_its_box_or_put_there_by_its_button() {
        let mut h = sample();
        h.app.materials = Some(Tab::All);
        h.settle();
        let into = |h: &mut Harness<Window>, what: &str| {
            // The one in the materials, at the right.
            let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some(what)).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            h.drag_at((r.x + 6.0, r.y + r.h / 2.0), (600.0, 750.0));
            h.settle();
        };
        let refs = |h: &Harness<Window>| h.app.drafts.get("p").map(|d| d.refs.iter().map(|r| format!("{} {}", r["kind"].as_str().unwrap(), r["id"].as_str().unwrap())).collect::<Vec<_>>()).unwrap_or_default();
        for (what, name) in [("聊天視窗設計規格", "grip-doc"), ("先做哪個？", "grip-poll"), ("兩位 agent 各自保留上下文", "grip-thread")] {
            let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some(what)).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            h.move_to((r.x + 6.0, r.y + r.h / 2.0));
            h.settle();
            picture(&mut h, name);
        }
        into(&mut h, "聊天視窗設計規格");
        into(&mut h, "先做哪個？");
        into(&mut h, "兩位 agent 各自保留上下文");
        assert_eq!(refs(&h), ["doc x", "poll q", "thread th"]);
        picture(&mut h, "quoted");
        // Once is enough.
        into(&mut h, "先做哪個？");
        assert_eq!(refs(&h).len(), 3);
        h.app.materials = Some(Tab::Tasks);
        h.settle();
        // Under the pointer, a plan has its grip and its button.
        let quotes = |h: &Harness<Window>| h.all(Role::Button).into_iter().filter(|e| e.name() == Some("引用到對話")).count();
        assert_eq!(quotes(&h), 0);
        let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("CPUI 介面驗收")).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.move_to((r.x + 6.0, r.y + r.h / 2.0));
        h.settle();
        assert_eq!(quotes(&h), 1);
        picture(&mut h, "quoted-grip");
        h.click(Role::Button, "引用到對話");
        h.settle();
        assert_eq!(refs(&h)[3..], ["todo l"]);
        h.app.drafts.get_mut("p").unwrap().refs.pop();
        into(&mut h, "CPUI 介面驗收");
        let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("CPUI 介面驗收")).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((r.x + 6.0, r.y + r.h / 2.0));
        h.settle();
        let r = h.find(Role::Label, "測試跨段選字").unwrap().rect();
        h.move_to((r.x + 6.0, r.y + r.h / 2.0));
        h.settle();
        picture(&mut h, "quoted-plan");
        into(&mut h, "驗證注音輸入");
        assert_eq!(refs(&h)[3..], ["todo l", "todo l"]);
        assert_eq!(h.app.drafts["p"].refs[4]["item"], "k");
        // Dropped anywhere else it goes nowhere.
        h.app.drafts.clear();
        let r = h.find(Role::Label, "核對聊天版面").unwrap().rect();
        h.drag_at((r.x + 6.0, r.y + r.h / 2.0), (500.0, 250.0));
        h.settle();
        assert!(refs(&h).is_empty());
    }

    #[test]
    fn an_answer_to_several_has_the_number_of_each_and_goes_to_it() {
        let mut all = vec![msg("1", 1, "you", "text", "第一個問題"), msg("2", 2, "you", "text", "第二個問題")];
        all.extend((3..40).map(|n| msg(&n.to_string(), n, "you", "text", &format!("第 {n} 句\n\n再一行"))));
        let mut answer = msg("40", 40, "a", "text", "#1\n可以。\n\n#2\n這個不建議。");
        answer["turn"] = true.into();
        let mut one = msg("41", 41, "b", "text", "同意。");
        (one["turn"], one["reply_to"]) = (true.into(), json!({ "msg": "39", "from": "you", "text": "" }));
        all.extend([answer, one]);
        let mut h = window(all);
        h.settle();
        assert!(["↩ #1", "↩ #2", "↩ #39", "可以。", "這個不建議。"].iter().all(|t| shows(&h, t)) && !shows(&h, "第一個問題"));
        picture(&mut h, "answers");
        h.click(Role::Link, "↩ #1");
        h.settle();
        assert!(shows(&h, "第一個問題"), "gone to");
    }

    #[test]
    fn what_is_said_in_several_goes_has_the_number_of_each() {
        let mut first = msg("2", 2, "a", "text", "現在開始做。");
        first["turn"] = true.into();
        let mut alone = msg("6", 6, "b", "text", "同意。");
        alone["turn"] = true.into();
        let mut h = window(vec![msg("1", 1, "you", "text", "可以動工"), first, msg("3", 3, "a", "text", "寫完了，在測試。"), msg("5", 5, "a", "text", "全部通過。"), alone]);
        h.settle();
        let y = |h: &Harness<Window>, t: &str| h.find(Role::Label, t).unwrap_or_else(|| panic!("no {t}")).rect().y;
        let down: Vec<f32> = ["#2", "現在開始做。", "#3", "寫完了，在測試。", "#5", "全部通過。"].iter().map(|t| y(&h, t)).collect();
        assert!(down.windows(2).all(|w| w[0] < w[1]), "each over its own words: {down:?}");
        assert!(!shows(&h, "#6"), "said in one go: the line over the turn has it");
        picture(&mut h, "goes");
    }

    #[test]
    fn an_answer_asked_for_again_folds_into_a_line() {
        let mut first = msg("2", 2, "a", "text", "第一次的回答");
        first["turn"] = true.into();
        let mut then = msg("4", 4, "a", "text", "第二次的回答");
        then["turn"] = true.into();
        let mut again = msg("3", 3, "you", "text", "");
        (again["asks"], again["reply_to"], again["to"]) = (json!(["redo"]), json!({ "msg": "2", "from": "a", "text": "" }), json!(["a"]));
        let mut h = window(vec![msg("1", 1, "you", "text", "問題"), first, again, then]);
        h.settle();
        assert!(h.app.lines["p"].1[1..3] == [Row::Earlier(1), Row::Redo(2)] && !shows(&h, "第一次的回答"));
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("redo");
        }
        h.click(Role::Button, "@claude · 先前的回答 · 已重答");
        h.settle();
        assert!(shows(&h, "第一次的回答") && shows(&h, "第二次的回答"));
    }

    #[test]
    fn a_to_do_list_shows_the_step_it_is_on_and_the_next_two() {
        let step = |text: &str, state: &str| json!({ "text": text, "state": state });
        let mut m = msg("2", 2, "a", "text", "我來做。");
        m["turn"] = true.into();
        let list = json!({ "id": "3", "seq": 3, "from": "a", "kind": "todo", "todos": [step("讀原版", "done"), step("寫程式", "doing"), step("測試", "todo"), step("裝進 dev", "todo"), step("回報", "todo"), step("收工", "todo")] });
        let mut h = window(vec![msg("1", 1, "you", "text", "做"), m, list, msg("4", 4, "a", "tool", "")]);
        h.app.model.apply(json!({ "t": "ws_status", "panel": "p", "agent": "a", "status": "thinking" }));
        let mut busy = h.app.model.chats["p"].clone();
        busy.members[0].status = "thinking".into();
        h.app.model.chats.insert("p".into(), busy);
        (0..3).for_each(|_| drop(h.frame()));
        let there = |h: &Harness<Window>| ["讀原版", "寫程式", "測試", "裝進 dev", "回報"].map(|s| shows(h, s));
        assert_eq!(there(&h), [false, true, true, true, false]);
        // The step it is on turns, but not while it waits for the human.
        let turns = |h: &Harness<Window>| !h.all(Role::ProgressIndicator).is_empty();
        assert!(turns(&h));
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "waiting_permission".into();
        h.frame();
        h.frame();
        assert!(!turns(&h));
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "thinking".into();
        h.frame();
        h.frame();
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("todo");
        }
        h.click(Role::Button, "顯示全部 6 項");
        h.frame();
        assert_eq!(there(&h), [true; 5]);
        h.click(Role::Button, "只看目前 3 項");
        h.click(Role::Button, "待辦 1 / 6");
        h.frame();
        assert_eq!(there(&h), [false, true, false, false, false], "shut: only which it is on");
        h.click(Role::Button, "待辦 1 / 6");
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "idle".into();
        h.settle();
        assert_eq!(there(&h), [false; 5]);
        h.get(Role::Button, "待辦 1 / 6 · 已停止");
        // One its agent named is told by that.
        let chat = h.app.model.chats.get_mut("p").unwrap();
        chat.members[0].status = "thinking".into();
        chat.messages.iter_mut().find(|m| m.kind == "todo").unwrap().title = "任務頁重做".into();
        h.settle();
        h.get(Role::Button, "任務頁重做 1 / 6");
        picture(&mut h, "todo-named");
    }

    #[test]
    fn what_a_master_decided_on_sharing_stands_over_its_list_or_alone() {
        let list = |id: &str, seq: u64, how: &str, why: &str, todos: Value| json!({ "id": id, "seq": seq, "from": "a", "kind": "todo", "turn": true, "title": "重做登入", "split": { "how": how, "why": why }, "todos": todos });
        let step = |id: u32, text: &str, state: &str| json!({ "id": id, "text": text, "state": state });
        let long = "Codex 改登入畫面，我改後端驗證，兩邊的檔案互不重疊，最後由 Codex 獨立檢查一次我改的權限判斷";
        let mut h = window(vec![msg("1", 1, "you", "text", "做"), list("2", 2, "share", long, json!([step(1, "看舊版", "done"), step(2, "改後端", "doing")])),
            msg("3", 3, "you", "text", "再改一個"), list("4", 4, "own", "只改一個設定，拆開沒有好處", json!([]))]);
        h.settle();
        assert!(shows(&h, "分工") && shows(&h, long));
        assert!(shows(&h, "自己做") && shows(&h, "只改一個設定，拆開沒有好處"));
        assert!(!shows(&h, "重做登入 0 / 0"), "with no list there is none to open");
        picture(&mut h, "todo-split");
        // Shut and over, it goes with the list.
        h.click(Role::Button, "重做登入 1 / 2 · 已停止");
        h.settle();
        assert!(!shows(&h, long) && shows(&h, "自己做"));
    }

    #[test]
    fn a_step_holds_what_was_done_for_it_and_moves_nothing() {
        let t0 = crate::look::now() - 200_000;
        let step = |id: u32, text: &str, state: &str, spans: Value| json!({ "id": id, "text": text, "state": state, "spans": spans });
        let tool = |n: u64, at: u64, name: &str, what: &str, end: u64| json!({ "id": format!("t{n}"), "seq": 10 + n, "ts": t0 + at, "from": "a", "kind": "tool", "name": name, "summary": what, "ended": if end > 0 { json!(t0 + end) } else { Value::Null }, "result": if end > 0 { json!("ok") } else { Value::Null } });
        let mut first = tool(1, 1_000, "Read", "AGENTS.md", 2_000);
        first["turn"] = true.into();
        let mind = json!({ "id": "m", "seq": 20, "ts": t0 + 6_000, "from": "a", "kind": "think", "live": false, "steps": [{ "text": "先分清楚是畫得慢，還是傳得慢", "start": t0 + 6_000, "end": t0 + 9_000 }] });
        let mut sent = tool(5, 30_000, "Agent", "查畫面怎麼傳過來", 70_000);
        sent["sub"] = json!({ "tools": 2, "report": "每次都傳整張畫面", "done": true, "ended": t0 + 70_000, "calls": [{ "id": "c1", "name": "Read", "summary": "main.rs", "ts": t0 + 31_000, "ended": t0 + 33_000 }] });
        let list = |s: Vec<Value>| json!({ "id": "l", "seq": 12, "ts": t0 + 5_000, "from": "a", "kind": "todo", "todos": s });
        let steps = |doing: usize| ["找出為什麼卡", "修好捲軸", "跑測試", "推上 GitHub", "寫說明", "發版"].iter().enumerate().map(|(i, t)| {
            let ends = [5_000, 80_000, 120_000, 150_000, 190_000, 191_000, 192_000];
            step(i as u32 + 1, t, if i < doing { "done" } else if i == doing { "doing" } else { "todo" }, if i < doing { json!([[t0 + ends[i], t0 + ends[i + 1]]]) } else if i == doing { json!([[t0 + ends[i], 0]]) } else { json!([]) })
        }).collect::<Vec<_>>();
        let kept = tool(9, 5_000, "mcp__recursion__todo_update", "#1", 5_010);
        let mut h = window(vec![msg("1", 1, "you", "text", "捲軸很卡"), first, list(steps(1)), kept, mind, tool(3, 10_000, "Grep", "scrollbar", 11_000), sent, tool(6, 90_000, "Edit", "main.rs", 91_000), tool(7, 95_000, "Bash", "cargo build", 0)]);
        let busy = |h: &mut Harness<Window>, status: &str| {
            let c = h.app.model.chats.get_mut("p").unwrap();
            (c.members[0].status, c.members[0].busy_at) = (status.into(), t0);
            c.rev += 1;
            (0..4).for_each(|_| drop(h.frame()));
        };
        busy(&mut h, "thinking");
        picture(&mut h, "steps-going");
        // Beside the list only what was done before it; what keeps the list isn't told.
        assert!(h.app.lines["p"].1.iter().any(|r| matches!(r, Row::Tools(c) if c.len() == 1)));
        assert!(!h.app.lines["p"].1.iter().any(|r| matches!(r, Row::Think { .. } | Row::Subs(_))));
        let place = |h: &Harness<Window>, name: &str| h.all(Role::Label).iter().find(|e| e.name() == Some(name)).map(|e| e.rect().y);
        let at = place(&h, "修好捲軸").unwrap();
        assert!(place(&h, "找出為什麼卡").is_none() && place(&h, "推上 GitHub").is_some());
        // More of it: other words on its line, and nothing moves.
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": tool(8, 96_000, "Bash", "cargo test", 0) }));
        (0..4).for_each(|_| drop(h.frame()));
        assert!(place(&h, "修好捲軸") == Some(at) && shows(&h, "Bash · cargo test"));
        // Opened while it goes on: what it took right under it, the next step right after. A long command
        // leaves the step's own words whole.
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": tool(8, 96_000, "Bash", &"cargo test --workspace ".repeat(12), 0) }));
        (0..4).for_each(|_| drop(h.frame()));
        let wide = |h: &Harness<Window>| h.all(Role::Label).iter().find(|e| e.name() == Some("修好捲軸")).unwrap().rect().w;
        assert!(wide(&h) > 50.0, "{}", wide(&h));
        h.click(Role::Label, "修好捲軸");
        (0..4).for_each(|_| drop(h.frame()));
        picture(&mut h, "steps-open");
        let gap = place(&h, "跑測試").unwrap() - at;
        assert!(gap < 28.0 + 3.0 * 26.0 + 12.0, "{gap}");
        // A subagent at work under it: named once, by its own name.
        let mut out = tool(20, 97_000, "Agent", "/root/todo_spacing", 0);
        out["sub"] = json!({ "tools": 0, "report": "", "done": false, "calls": [] });
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": out }));
        (0..4).for_each(|_| drop(h.frame()));
        assert_eq!(h.all(Role::Label).iter().filter(|e| e.name().is_some_and(|n| n.contains("todo_spacing"))).map(|e| e.name().unwrap().to_string()).collect::<Vec<_>>(), ["todo_spacing"]);
        picture(&mut h, "steps-sub");
        h.click(Role::Label, "修好捲軸");
        (0..4).for_each(|_| drop(h.frame()));
        // The next step begins: as many show.
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": list(steps(3)) }));
        (0..4).for_each(|_| drop(h.frame()));
        assert_eq!((place(&h, "推上 GitHub"), place(&h, "發版").is_some()), (Some(at), true));
        // 👎 on the first shown.
        let r = h.all(Role::Button).iter().filter(|e| e.name() == Some("不對：要它回來重查這一項")).map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((r.x + 5.0, r.y + 5.0));
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "step_wrong", "panel": "p", "msg": "l", "step": 4 }));
        let mut wrong = steps(3);
        (wrong[1]["redo"], wrong[1]["state"]) = ("again".into(), "doing".into());
        wrong[1]["spans"] = json!([[t0 + 80_000, t0 + 120_000], [t0 + 195_000, 0]]);
        (wrong[3]["state"], wrong[3]["spans"]) = ("todo".into(), json!([[t0 + 150_000, t0 + 195_000]]));
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": list(wrong) }));
        (0..4).for_each(|_| drop(h.frame()));
        assert!(shows(&h, "1 項重查中") && place(&h, "修好捲軸") == Some(at));
        picture(&mut h, "steps-again");
        // Done: shut by itself. Opened again, one opens to all it took.
        let mut done = steps(6);
        done[1]["redo"] = "checked".into();
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": list(done) }));
        busy(&mut h, "idle");
        h.settle();
        assert!(place(&h, "推上 GitHub").is_none() && place(&h, "發版").is_none());
        let head = h.all(Role::Button).iter().find_map(|e| e.name().filter(|n| n.starts_with("待辦 6 / 6")).map(str::to_string)).unwrap();
        h.click(Role::Button, &head);
        h.settle();
        h.click(Role::Button, "顯示全部 6 項");
        h.settle();
        h.click(Role::Label, "跑測試");
        h.settle();
        // One is open at a time.
        h.click(Role::Label, "找出為什麼卡");
        h.settle();
        assert_eq!(h.app.unfolded.iter().filter(|k| k.starts_with("step:")).count(), 1);
        h.click(Role::Label, "找出為什麼卡");
        h.settle();
        h.click(Role::Label, "找出為什麼卡");
        h.settle();
        assert!(["先分清楚是畫得慢，還是傳得慢", "查畫面怎麼傳過來", "scrollbar"].iter().all(|t| shows(&h, t)));
        picture(&mut h, "steps-done");
        // Shut whole, a line.
        h.click(Role::Button, &head);
        h.settle();
        assert!(place(&h, "找出為什麼卡").is_none() && place(&h, "發版").is_none());
    }

    #[test]
    fn what_is_unfolded_at_the_end_stays_under_the_pointer() {
        let t0 = 1_766_000_000_000u64;
        let steps: Vec<Value> = (0..6u64).map(|i| json!({ "id": i + 1, "text": format!("第{i}項"), "state": "done", "spans": [[t0 + i * 10_000, t0 + (i + 1) * 10_000]] })).collect();
        let tool = |n: u64, at: u64| json!({ "id": format!("t{n}"), "seq": 40 + n, "ts": t0 + at, "from": "a", "kind": "tool", "name": "Read", "summary": format!("檔{n}"), "ended": t0 + at + 100, "result": "ok" });
        let mut sent = tool(9, 5_000);
        (sent["name"], sent["summary"], sent["sub"]) = ("Agent".into(), "查做法".into(), json!({ "tools": 1, "report": "", "done": true, "ended": t0 + 9_000, "calls": [] }));
        sent["result"] = "[Subagent hand-back] Not from the user. The report follows:\n  - **找到了**\n  - 第二點".into();
        let mut all: Vec<Value> = (1..30).map(|i| msg(&i.to_string(), i, "you", "text", "前面的話")).collect();
        all.push(json!({ "id": "l", "seq": 35, "ts": t0, "from": "a", "kind": "todo", "turn": true, "todos": steps }));
        all.extend((1..5).map(|n| tool(n, n * 1_000)));
        all.push(sent);
        let mut h = window(all);
        h.settle();
        let y = |h: &Harness<Window>, name: &str| h.all(Role::Label).iter().find(|e| e.name() == Some(name)).map(|e| e.rect().y);
        h.click(Role::Button, "待辦 6 / 6 · 1m 0s");
        h.settle();
        h.click(Role::Button, "顯示全部 6 項");
        h.settle();
        let at = y(&h, "第0項").unwrap();
        h.click(Role::Label, "第0項");
        h.settle();
        assert!(y(&h, "第0項") == Some(at) && shows(&h, "檔4"));
        h.scroll_at((700.0, 300.0), 0.0, 150.0);
        h.settle();
        let at = y(&h, "第0項").unwrap();
        // What Claude Code says to the agent before the report isn't of it.
        h.click(Role::Label, "查做法");
        h.settle();
        assert!(y(&h, "第0項") == Some(at) && shows(&h, "第二點") && !shows(&h, "hand-back"));
        // The few again: the one that is open among them.
        h.click(Role::Button, "只看目前 3 項");
        h.settle();
        assert!(y(&h, "第0項") == Some(at) && y(&h, "第5項").is_none());
        // Back at the end, it is kept to again.
        h.scroll_at((700.0, 300.0), 0.0, 9000.0);
        h.settle();
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": msg("99", 99, "you", "text", "新的一句") }));
        h.settle();
        assert!(shows(&h, "新的一句") && h.app.kept.is_none() && h.app.at.0 >= h.app.at.1 - 1.0, "{:?}", h.app.at);
    }

    #[test]
    fn the_step_opened_last_is_among_the_few_though_another_was_open_before() {
        let t0 = 1_766_000_000_000u64;
        let steps: Vec<Value> = (0..6u64).map(|i| json!({ "id": i + 1, "text": format!("第{i}項"), "state": "done", "spans": [[t0 + i * 10_000, t0 + (i + 1) * 10_000]] })).collect();
        let mut all = vec![json!({ "id": "l", "seq": 1, "ts": t0, "from": "a", "kind": "todo", "turn": true, "todos": steps })];
        all.extend((0..6u64).map(|n| json!({ "id": format!("t{n}"), "seq": 2 + n, "ts": t0 + n * 10_000 + 1_000, "from": "a", "kind": "tool", "name": "Read", "summary": format!("檔{n}"), "ended": t0 + n * 10_000 + 1_100, "result": "ok" })));
        let mut h = window(all);
        h.settle();
        h.click(Role::Button, "待辦 6 / 6 · 1m 0s");
        h.settle();
        // Each from the few that the one before left: down, up, and in the middle.
        h.click(Role::Label, "第3項");
        h.settle();
        assert!(shows(&h, "檔3"));
        for i in [0, 5, 2, 4, 1] {
            h.click(Role::Button, "顯示全部 6 項");
            h.settle();
            h.click(Role::Label, &format!("第{i}項"));
            h.settle();
            h.click(Role::Button, "只看目前 3 項");
            h.settle();
            assert!(shows(&h, &format!("第{i}項")) && shows(&h, &format!("檔{i}")), "{i}");
            assert_eq!((0..6).filter(|n| shows(&h, &format!("第{n}項"))).count(), 3);
        }
    }

    #[test]
    fn two_agents_at_work_have_a_line_of_tools_each() {
        let m: Vec<Msg> = [msg("1", 1, "a", "tool", ""), msg("2", 2, "b", "tool", ""), msg("3", 3, "a", "tool", ""), msg("4", 4, "b", "tool", "")].into_iter().map(|v| serde_json::from_value(v).unwrap()).collect();
        assert_eq!(rows(&m, false, &Default::default(), &[]), [Row::Name(0), Row::Tools(vec![0, 2]), Row::Name(1), Row::Tools(vec![1, 3])]);
    }

    #[test]
    fn a_button_goes_to_what_an_agent_said_last() {
        let many = |r: std::ops::Range<u64>, who: &str| r.map(|i| msg(&format!("m{i}"), i, who, "text", &format!("話 {i}"))).collect::<Vec<_>>();
        let mut all = many(1001..1200, "you");
        all.insert(0, msg("m1000", 1000, "a", "text", "最後說的"));
        let mut h = window(all.clone());
        h.settle();
        assert!(h.find(Role::Label, "最後說的").is_none());
        h.app.acts.push(Act::Latest { panel: "p".into(), member: "a".into() });
        h.settle();
        assert!(h.find(Role::Label, "最後說的").is_some());
        assert!(h.app.find.jump.is_none() && h.app.find.latest.is_none());
        // By the button in the chat's settings, and by the one in the box's list of agents.
        h.app.open_gear("p", None);
        h.settle();
        picture(&mut h, "latest-gear");
        for list in [false, true] {
            let mut h = window(all.clone());
            h.settle();
            if list {
                let r = h.all(Role::Label).iter().filter(|e| e.name() == Some("@claude")).map(|e| e.rect()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
                h.click_at((r.x + 5.0, r.y + 5.0));
            } else {
                h.app.open_gear("p", None);
            }
            h.settle();
            // The pointer comes first, and another button with it.
            let r = h.all(Role::Button).iter().find(|e| e.name() == Some("到它最新的回覆")).unwrap().rect();
            h.move_to((r.x + 5.0, r.y + 5.0));
            h.settle();
            h.click(Role::Button, "到它最新的回覆");
            h.settle();
            assert!(h.find(Role::Label, "最後說的").is_some(), "{list}");
        }
        // What another asked it and it answered since is later: its card, opened.
        let mut asked = msg("q", 1100, "b", "inquiry", "看一下");
        (asked["whom"], asked["state"], asked["answer"], asked["ended"]) = ("a".into(), "answered".into(), "看過了".into(), 5000.into());
        all.insert(100, asked);
        let mut h = window(all);
        h.settle();
        h.app.acts.push(Act::Latest { panel: "p".into(), member: "a".into() });
        h.settle();
        assert!(h.find(Role::Label, "看過了").is_some());
        // Not fetched yet: asked for once, and gone to when it is here; or said that there is none.
        for there in [true, false] {
            let mut h = window(many(801..1001, "you"));
            h.app.model.chats.get_mut("p").unwrap().older = 800;
            h.settle();
            h.app.acts.push(Act::Latest { panel: "p".into(), member: "a".into() });
            h.settle();
            let asks = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["last_of"] == "a").count();
            assert_eq!(asks(&h), 1);
            let mut old = many(701..801, "you");
            old[0] = msg("x", 701, if there { "a" } else { "you" }, "text", "很久以前");
            h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": old, "older": 700 }));
            h.settle();
            assert_eq!((h.find(Role::Label, "很久以前").is_some(), asks(&h)), (there, 1));
            assert!(h.app.find.latest.is_none());
            // Gone to, the log is near its first line and asks for those before it itself.
            assert_eq!(h.app.model.chats["p"].loading_older, there);
        }
        // Words of its are here, but a card from before them was answered since.
        let mut here = many(801..1001, "you");
        here[50] = msg("w", 851, "a", "text", "先說的");
        let mut h = window(here);
        h.app.model.chats.get_mut("p").unwrap().older = 800;
        h.settle();
        h.app.acts.push(Act::Latest { panel: "p".into(), member: "a".into() });
        h.settle();
        let mut old = msg("q", 800, "b", "inquiry", "看一下");
        (old["whom"], old["state"], old["answer"], old["ended"]) = ("a".into(), "answered".into(), "看過了".into(), 5000.into());
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": [old], "older": 799 }));
        h.settle();
        // In the middle of a turn, which is shown once its beginning is here.
        assert!(h.app.find.jump.is_some() && h.app.model.chats["p"].loading_older);
        let mut begun = msg("t", 799, "b", "text", "開始");
        begun["turn"] = true.into();
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": [begun], "older": 798 }));
        h.settle();
        assert!(h.find(Role::Label, "看過了").is_some());
    }

    /// The names, thoughts and tools that turn, by their messages.
    #[test]
    fn of_an_agent_at_work_only_the_row_it_is_on_turns() {
        let text = |id: &str, seq: u64, from: &str| { let mut m = msg(id, seq, from, "text", "x"); m["ts"] = seq.into(); m };
        let begun = |mut m: Value| { m["turn"] = true.into(); m };
        let turners = |all: Vec<Value>, busy_at: u64| {
            let mut h = window(all);
            let c = h.app.model.chats.get_mut("p").unwrap();
            (c.members[0].status, c.members[0].busy_at) = ("thinking".into(), busy_at);
            c.rev += 1;
            (0..3).for_each(|_| drop(h.frame()));
            let chat = &h.app.model.chats["p"];
            crate::chat::turns(chat, &h.app.lines["p"].1).1.values().map(|&at| chat.messages[at].id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(turners(vec![text("1", 1, "a"), text("2", 2, "you"), begun(text("3", 3, "a"))], 3), ["3"]);
        // Asked by another agent: that turns where it was asked, and none of what it shared itself
        // (two names, two cards) in this turn or the one before.
        let asked = |id: &str, seq: u64, first: bool| {
            let mut m = if first { begun(text(id, seq, "a")) } else { text(id, seq, "a") };
            m["ask"] = "q".into();
            m
        };
        assert!(turners(vec![asked("1", 1, true), text("2", 2, "a"), asked("3", 3, true), text("4", 4, "a")], 3).is_empty());
        // Its name is said twice in a turn of its own: the last one turns.
        assert_eq!(turners(vec![begun(text("1", 1, "a")), asked("2", 2, false), text("3", 3, "a")], 1), ["3"]);
    }

    #[test]
    fn enter_sends_what_is_written_and_shift_enter_starts_a_line() {
        let mut h = window(vec![msg("1", 1, "a", "text", "hello")]);
        h.settle();
        h.type_text("一");
        h.hold_shift(true);
        h.key(Key::Enter);
        h.hold_shift(false);
        h.type_text("二");
        assert_eq!(h.app.drafts["p"].text, "一\n二");
        h.key(Key::Enter);
        assert_eq!(h.app.drafts["p"].text, "", "sent, and nothing of the Enter left");
    }

    #[test]
    fn what_is_written_stays_while_the_daemon_is_away() {
        let mut h = window(vec![]);
        h.app.away = Some("gone".into());
        h.settle();
        h.type_text("wait");
        h.key(Key::Enter);
        assert_eq!(h.app.drafts["p"].text, "wait");
    }

    #[test]
    fn a_long_chat_opens_at_its_end_and_its_tools_unfold() {
        let mut m: Vec<Value> = (1..400).map(|i| msg(&format!("m{i}"), i, "a", "text", &format!("message {i}"))).collect();
        m.push(msg("t", 400, "a", "tool", ""));
        let mut h = window(m);
        h.settle();
        assert!(h.find(Role::Label, "message 399").is_some());
        assert!(h.find(Role::Label, "message 1").is_none(), "only what is in view is drawn");
        h.click(Role::Button, "跑了 1 個工具");
        h.settle();
        assert!(h.find(Role::Label, "Bash").is_some());
    }

    #[test]
    fn a_chat_at_rest_draws_nothing_more() {
        // A step's list between two calls has no result of its own: nothing is running for that.
        let steps = json!({ "id": "s", "seq": 2, "from": "a", "kind": "todo" });
        let mut h = window(vec![msg("t", 1, "a", "tool", ""), steps, msg("u", 3, "a", "tool", "")]);
        h.settle();
        assert!(h.find(Role::Button, "跑了 2 個工具").is_some());
    }

    /// Draws a chat's file, to look at: `CHAT=<workspaces/….json> CPUI_UPDATE_SNAPSHOTS=1 cargo
    /// test look -- --ignored` leaves tests/snapshots/<system>/look.png.
    #[test]
    #[ignore]
    fn look() {
        let mut ws: Value = serde_json::from_slice(&crate::sys::fs::read(std::env::var("CHAT").unwrap()).unwrap()).unwrap();
        let all = ws["messages"].as_array_mut().unwrap();
        let skip = all.len().saturating_sub(200 + std::env::var("BACK").map_or(0, |b| b.parse().unwrap()));
        let latest: Vec<Value> = all.drain(skip..).take(200).collect();
        let mut h = window(vec![]);
        ws["messages"] = latest.into();
        ws["older"] = json!(0);
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": ws }));
        if let (Ok(cwd), Some(p)) = (std::env::var("CWD"), h.app.model.projects.first_mut()) {
            p.cwd = cwd;
        }
        // Not until it rests: an agent of it may be at work.
        for _ in 0..40 {
            h.frame();
            crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(20));
        }
        h.assert_snapshot("look");
    }

    /// Against a real daemon: `JOIN=<its folder> cargo test joins -- --ignored`. Reads only.
    #[test]
    #[ignore]
    fn joins() {
        let mut h = Harness::with(Setup::new().size(1100, 700).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), Window::new(std::env::var("JOIN").unwrap().into(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            let t = crate::sys::time::Instant::now();
            while !f(&h.app) {
                assert!(t.elapsed().as_secs() < 20, "{what}");
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
                h.frame();
            }
            eprintln!("{what}: {} ms", t.elapsed().as_millis());
        };
        until(&mut h, "projects listed", &|w| !w.model.projects.is_empty());
        let p = std::env::var("PANEL").unwrap();
        h.app.open(&p);
        until(&mut h, "chat open", &|w| w.model.chats.contains_key(&p));
        let (had, older) = (h.app.model.chats[&p].messages.len(), h.app.model.chats[&p].older);
        assert!(older > 0);
        h.settle();
        for _ in 0..600 {
            h.scroll_at((700.0, 300.0), 0.0, -400.0);
            if h.app.model.chats[&p].messages.len() > had {
                break;
            }
            crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
        }
        let c = &h.app.model.chats[&p];
        assert!(c.messages.len() > had && c.older < older, "scrolled up: earlier ones fetched");
        assert!(c.messages.windows(2).all(|m| m[0].seq < m[1].seq));
        eprintln!("{had} → {} messages, {} older", c.messages.len(), c.older);
        h.resize(732.0, 861.0);
        for _ in 0..20 {
            h.frame();
        }
        h.assert_snapshot("joined");
    }

    /// A chat of messages of all heights, in a window drawn at 120 Hz.
    struct Drawn {
        w: Window,
        ctx: cpui::Context,
        target: cpui::Offscreen,
        now: crate::sys::time::Instant,
    }

    impl Drawn {
        fn new() -> Drawn {
            let mut w = Window::new(PathBuf::new(), true);
            w.away = None;
            w.open = Some("p".into());
        w.tabs = vec!["p".into()];
            let messages: Vec<Value> = (200..400).map(tall).collect();
            w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": messages, "older": 200 } }));
            let mut d = Drawn { w, ctx: cpui::Context::new(crate::look::theme(crate::look::palette("default-dark").unwrap())), target: cpui::Offscreen::new(1100.0, 700.0, 1.0).unwrap(), now: crate::sys::time::Instant::now() };
            d.ctx.input.pointer = Some((700.0, 300.0));
            for _ in 0..10 {
                d.frame();
            }
            d
        }

        /// Whether more is to be drawn, and how far the view moved against what it shows.
        fn frame(&mut self) -> (bool, f32) {
            self.now += crate::sys::time::Duration::from_micros(8333);
            self.ctx.input.time = Some(self.now);
            let was = self.w.at.0 - self.w.at.1;
            let more = self.ctx.frame(&mut self.target, &mut self.w).repaint;
            (more, self.w.at.0 - self.w.at.1 - was)
        }
    }

    fn tall(i: u64) -> Value {
        msg(&format!("m{i}"), i, "a", if i % 200 < 3 { "tool" } else { "text" }, &"line\n\n".repeat(1 + (i * 7 % 5) as usize))
    }

    #[test]
    fn the_sidebar_slides_and_the_chat_goes_along() {
        let mut d = Drawn::new();
        d.ctx.input.pointer = None;
        for open in [false, true] {
            d.w.prefs.side_open = open;
            let (mut seen, mut from_end) = (vec![], vec![]);
            while d.frame().0 && seen.len() < 60 {
                seen.push(d.w.sight);
                from_end.push(d.w.at.1 - d.w.at.0);
            }
            assert!((16..30).contains(&seen.len()), "0.18 s at 120 Hz, then at rest: {seen:?}");
            assert!(seen.windows(2).all(|w| if open { w[0] <= w[1] } else { w[0] >= w[1] }));
            assert_eq!(d.w.sight, open as u8 as f32);
            assert!(from_end.iter().all(|e| *e < 1.0), "the latest message stays in sight: {from_end:?}");
        }
    }

    #[test]
    fn folding_the_sidebar_keeps_the_keyboard_where_it_was() {
        let mut h = window(vec![msg("1", 1, "a", "text", "hello")]);
        h.settle();
        h.type_text("一");
        h.app.prefs.side_open = false;
        h.settle();
        h.type_text("二");
        assert!(h.find(Role::Button, "設定").is_none() && h.find(Role::Button, "上一頁").is_some());
        h.click(Role::Button, "展開側欄（Ctrl+Shift+B）");
        h.settle();
        assert!(h.app.prefs.side_open);
        assert_eq!(h.app.drafts["p"].text, "一二");
    }

    /// The slide frame by frame, to look at, and what it costs: `CHAT=<workspaces/….json> cargo
    /// test slide -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn slide() {
        let mut ws: Value = serde_json::from_slice(&crate::sys::fs::read(std::env::var("CHAT").unwrap()).unwrap()).unwrap();
        let all = ws["messages"].as_array_mut().unwrap();
        let latest: Vec<Value> = all.drain(all.len().saturating_sub(200)..).collect();
        ws["messages"] = latest.into();
        ws["older"] = json!(0);
        let mut d = Drawn::new();
        d.target = cpui::Offscreen::new(1280.0, 820.0, 2.0).unwrap();
        d.ctx.input.pointer = None;
        d.w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": ws }));
        for _ in 0..30 {
            d.frame();
        }
        if let Ok(dir) = std::env::var("SHOTS") {
            for i in 0..64 {
                d.w.prefs.side_open = i >= 32;
                d.frame();
                crate::sys::fs::write(format!("{dir}/{i:02}.raw"), d.target.snapshot().pixels.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            }
        }
        for open in [false, true, false, true] {
            d.w.prefs.side_open = open;
            let mut took: Vec<f64> = (0..32)
                .map(|_| {
                    let t = crate::sys::time::Instant::now();
                    d.frame();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!("open {open}: median {:.1} ms, most {:.1}, all {:.0}", took[16], took[31], took.iter().sum::<f64>());
        }
    }

    #[test]
    fn a_swipe_goes_on_after_the_fingers_lift_and_comes_to_rest() {
        let mut d = Drawn::new();
        for i in 0..12 {
            d.ctx.input.scroll_began = i == 0;
            d.ctx.input.scroll = -20.0;
            d.frame();
        }
        d.ctx.input.scroll_ended = true;
        let (mut gone, mut frames, mut before) = (0.0, 0, f32::INFINITY);
        loop {
            let (more, by) = d.frame();
            assert!(by <= 0.0 && frames < 300, "on the same way, and not forever");
            if frames > 2 {
                assert!(-by <= before + 1.5, "slower and slower");
                before = -by;
            }
            gone -= by;
            frames += 1;
            if !more {
                break;
            }
        }
        // A Mac sends what comes after the fingers itself: nothing is added to it.
        let goes_on = if cfg!(target_os = "macos") { 0.0..1.0 } else { 300.0..900.0 };
        assert!(goes_on.contains(&gone), "{gone}");
    }

    #[test]
    fn the_scrollbar_follows_the_hand_while_rows_are_measured() {
        let mut d = Drawn::new();
        // At the window's very edge.
        let mut y = 590.0;
        d.ctx.input.pointer = Some((1099.0, y));
        d.frame();
        (d.ctx.input.pressed, d.ctx.input.down) = (true, true);
        d.frame();
        for i in 0..650 {
            let rests = i % 10 == 9;
            y -= if rests { 0.0 } else { 1.0 };
            d.ctx.input.pointer = Some((1099.0, y));
            let by = d.frame().1;
            assert!(by <= 1.0 && by > -75.0 && (!rests || by > -1.0), "{i}: moved by {by}");
        }
        assert_eq!(d.w.at.0, 0.0, "the top of the bar is the top of the chat");
        for _ in 0..700 {
            y += 1.0;
            d.ctx.input.pointer = Some((1099.0, y));
            assert!(d.frame().1 >= -1.0);
        }
        assert_eq!(d.w.at.0, d.w.at.1, "and its end the end");
    }

    #[test]
    fn earlier_messages_leave_the_view_where_it_is() {
        let mut d = Drawn::new();
        for _ in 0..100 {
            d.ctx.input.scroll = -1000.0;
            d.frame();
        }
        assert_eq!(d.w.at.0, 0.0);
        let from_end = d.w.at.1;
        // The tools it began with are the end of a longer run of them.
        let mut older: Vec<Value> = (1..200).map(tall).collect();
        older.push(msg("m199b", 199, "a", "tool", ""));
        d.w.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": older, "older": 0 }));
        for _ in 0..3 {
            d.frame();
        }
        let moved = d.w.at.1 - d.w.at.0 - from_end;
        assert!(d.w.at.0 > 1000.0 && moved.abs() < 60.0, "{:?}, moved by {moved}", d.w.at);
    }

    /// The design's own sample, to be laid beside its pictures: `CPUI_UPDATE_SNAPSHOTS=1 cargo
    /// test design -- --ignored`.
    #[test]
    #[ignore]
    fn design() {
        // As the window is on this machine: its font, two pixels to a point.
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        let setup = |id: &str| Setup::new().size(1280, 820).scale(2.0).fonts(fonts.clone()).theme(crate::look::theme(crate::look::palette(id).unwrap()));
        let mut h = Harness::with(setup("claude-dark"), sample().app);
        h.app.model.closed = (0..58).map(|i| crate::model::Closed { id: i.to_string(), what: "x".into(), ..Default::default() }).collect();
        h.settle();
        h.assert_snapshot("chat");
        h.app.prefs.theme = "default-dark".into();
        h.settle();
        h.assert_snapshot("default-dark");
        h.app.prefs.side_open = false;
        h.settle();
        h.assert_snapshot("folded");
        h.app.prefs.side_open = true;
        h.settle();
        h.app.prefs.theme = "claude-dark".into();
        for (tab, name) in [(Tab::All, "mat"), (Tab::Threads, "thread"), (Tab::Tasks, "tasks"), (Tab::Polls, "polls")] {
            h.app.materials = Some(tab);
            h.settle();
            h.assert_snapshot(name);
        }
        h.app.materials = None;
        h.settle();
        h.click(Role::Button, "請 agent 用某個 Skill 回答");
        h.settle();
        h.assert_snapshot("skills");
        h.key(Key::Escape);
        h.settle();
        h.click_at((1000.0, 779.0));
        h.settle();
        h.assert_snapshot("members");
        h.key(Key::Escape);
        h.settle();
        h.click_at((500.0, 750.0));
        h.type_text("@");
        h.settle();
        h.assert_snapshot("mention");
        h.key(Key::Backspace);
        with_settings(&mut h);
        for (to, name) in [(None, "set-chat"), (Some(Spot::Agent("a".into())), "set-agents"), (Some(Spot::Extra(None, crate::extras::Kind::Skills)), "set-extras"), (Some(Spot::Add), "set-join")] {
            h.app.open_gear("p", to);
            h.settle();
            h.assert_snapshot(name);
        }
        h.app.open_project("s".into());
        h.settle();
        h.assert_snapshot("set-project");
        h.app.set.project = None;
        h.app.materials = None;
        with_reports(&mut h);
        h.app.model.apply(with_home());
        h.app.open(WELCOME);
        h.settle();
        h.assert_snapshot("welcome");
        h.app.open(crate::home::DASHBOARD);
        h.app.prefs.dash.tab = "usage".into();
        h.app.model.reports.usage = None;
        // As it is while it waits, and on its way once that came.
        h.advance(Duration::from_millis(300));
        h.assert_snapshot("dash-bones");
        with_reports(&mut h);
        h.advance(Duration::from_millis(250));
        h.assert_snapshot("dash-moving");
        h.settle();
        h.assert_snapshot("dash-usage");
        h.click(Role::Label, "協作");
        h.advance(Duration::from_millis(200));
        with_reports(&mut h);
        h.settle();
        h.assert_snapshot("dash-team");
        for (tab, open) in [("工具與資料", "cargo"), ("錯誤", "驗證")] {
            // The tab, not a column of that name under it.
            let at = h.all(Role::Label).iter().filter(|x| x.name() == Some(tab)).map(|x| x.center()).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            h.click_at(at);
            h.advance(Duration::from_millis(200));
            with_reports(&mut h);
            h.settle();
            // The first by that name is a card's; the list's comes after it.
            let of = h.all(Role::Label).iter().filter(|x| x.name() == Some(open)).map(|x| x.rect()).nth((tab == "錯誤") as usize).unwrap();
            h.click_at((of.x + 5.0, of.y + 5.0));
            h.settle();
            h.assert_snapshot(match tab { "工具與資料" => "dash-tools", _ => "dash-errors" });
        }
        h.app.open("p");
        h.shortcut(Shortcut::command(','));
        h.settle();
        for (page, name) in [("一般", "app-general"), ("Agents", "app-agents"), ("帳號", "app-accounts"), ("擴充功能", "app-extras"), ("咒語", "app-spells"), ("儲存空間", "app-storage"), ("快捷鍵", "app-keys"), ("軟體資訊", "app-about")] {
            h.app.page(page);
            // It asks as it opens, and turns till that comes.
            h.advance(Duration::from_millis(200));
            with_reports(&mut h);
            h.settle();
            h.assert_snapshot(name);
        }
        h.app.page("一般");
        h.settle();
        h.click_at((620.0, 274.0));
        h.settle();
        h.assert_snapshot("app-themes");
        h.key(Key::Escape);
        h.settle();
        h.key(Key::Escape);
        h.settle();
        let mut h = Harness::with(setup("default-light"), h.app);
        h.app.prefs.theme = "default-light".into();
        h.app.formats = true;
        h.settle();
        h.assert_snapshot("light");
    }

    #[test]
    fn who_is_at_work_is_said_over_the_box_and_escape_there_stops_them() {
        let mut h = sample();
        h.advance(Duration::from_millis(600));
        let there = |h: &Harness<Window>, t: &str| h.find(Role::Label, t).is_some();
        assert!(!there(&h, "esc 全部停止"));
        let stops = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["t"] == "ws_stop").count();
        h.key(Key::Escape);
        assert_eq!(stops(&h), 0, "nothing to stop");
        let chat = h.app.model.chats.get_mut("p").unwrap();
        (chat.members[0].status, chat.members[1].status) = ("thinking".into(), "thinking".into());
        h.advance(Duration::from_millis(600));
        assert!(there(&h, "@claude、@codex 思考中…"));
        let calm = |h: &mut Harness<Window>| drop(h.advance(crate::sys::time::Duration::from_millis(600)));
        for (seq, state) in [(20, "doing"), (21, "done")] {
            h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "todo", "seq": 20, "from": "a", "kind": "todo", "todos": [{ "text": "看原版", "state": state }, { "text": "補提示", "state": if seq == 20 { "todo" } else { "doing" } }] } }));
            calm(&mut h);
            assert!(there(&h, if seq == 20 { "@claude 正在：看原版（1 / 2）" } else { "@claude 正在：補提示（2 / 2）" }));
        }
        assert!(there(&h, "· @codex 思考中…") && there(&h, "esc 全部停止"));
        // Its context full, it makes room first; and a turn begun since isn't at the last one's step.
        let first = |h: &mut Harness<Window>, status: &str, since: u64| {
            let m = &mut h.app.model.chats.get_mut("p").unwrap().members[0];
            (m.status, m.busy_at) = (status.into(), since);
        };
        first(&mut h, "compacting", 0);
        calm(&mut h);
        assert!(there(&h, "@claude 壓縮中…"));
        first(&mut h, "thinking", u64::MAX);
        calm(&mut h);
        assert!(there(&h, "@claude、@codex 思考中…"));
        first(&mut h, "thinking", 0);
        calm(&mut h);
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("busy");
        }
        // Escape closes a menu first, and ends a word of an input method.
        h.click_at((1040.0, 779.0));
        calm(&mut h);
        h.key(Key::Escape);
        calm(&mut h);
        assert_eq!(stops(&h), 0, "the menu's");
        h.click_at((500.0, 750.0));
        h.compose("ㄋㄧ");
        h.key(Key::Escape);
        assert_eq!(stops(&h), 0, "the word's");
        h.compose("");
        calm(&mut h);
        h.key(Key::Escape);
        assert_eq!(stops(&h), 1);
        // Another turn has no list yet.
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "next", "seq": 30, "from": "a", "kind": "text", "turn": true, "text": "好" } }));
        h.advance(Duration::from_millis(600));
        assert!(there(&h, "@claude、@codex 思考中…"));
    }

    #[test]
    fn the_limits_unfold_under_the_agents_and_are_asked_for_anew() {
        let mut h = sample();
        h.settle();
        let there = |h: &Harness<Window>, t: &str| h.find(Role::Label, t).is_some();
        assert!(!there(&h, "用量"), "no accounts yet");
        let now = crate::look::now();
        let of = |id: &str, kind: &str, name: &str, email: &str| json!({ "id": id, "kind": kind, "name": name, "email": email, "logged_in": true, "usage": { "five_hour": 0.07, "seven_day": 0.19 }, "resets": { "five_hour": now / 1000 + 7530, "seven_day": now / 1000 - 60 }, "usage_at": now });
        let (mut old, mut out) = (of("c", "codex", "個人", ""), of("d", "claude", "新的", ""));
        old["usage_at"] = json!(now - 7_500_000);
        (out["logged_in"], out["usage"]) = (json!(false), json!({}));
        let all = json!({ "t": "accounts", "accounts": [old, of("a", "claude", "工作", "a@example.com"), of("b", "claude", "同一個", "a@example.com"), out] });
        h.app.model.apply(all.clone());
        h.settle();
        assert!(there(&h, "用量") && !there(&h, "Claude · 工作"), "folded at first");
        let asked = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["t"] == "accounts_refresh").count();
        h.click(Role::Label, "用量");
        h.frame();
        assert_eq!(asked(&h), 1);
        // The numbers come: it stops turning.
        h.app.asked_usage = 0;
        h.app.model.apply(all);
        h.settle();
        assert!(there(&h, "Claude · 工作") && there(&h, "a@example.com") && there(&h, "2 個帳號共用這個登入") && !there(&h, "Claude · 同一個"));
        assert!(there(&h, "Codex · 個人") && there(&h, "2 小時前") && there(&h, "還沒登入"));
        let count = |t: &str| h.all(Role::Label).iter().filter(|e| e.name() == Some(t)).count();
        assert_eq!((count("5h 7% · 週 19%"), count("5h 2 小時 5 分後 · 週 已重置") + count("5h 2 小時 6 分後 · 週 已重置")), (2, 2));
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("usage");
        }
        h.click(Role::Button, "重新讀取所有帳號的用量");
        assert_eq!(asked(&h), 2);
        h.app.asked_usage = 0;
        h.click(Role::Label, "Codex · 個人");
        h.settle();
        assert!(h.all(Role::Button).iter().any(|e| e.name() == Some("移除帳號")), "the accounts' page");
        h.key(Key::Escape);
        h.settle();
        h.click(Role::Label, "用量");
        h.settle();
        assert!(!there(&h, "Claude · 工作"));
        assert_eq!(asked(&h), 2, "folding asks nothing");
    }

    #[test]
    fn a_claude_token_is_tested_and_then_saved() {
        let there = |h: &Harness<Window>, t: &str| h.all(Role::Label).iter().any(|e| e.name().is_some_and(|n| n.contains(t)));
        let mut h = sample();
        h.app.model.apply(json!({ "t": "accounts", "accounts": [{ "id": "k", "kind": "claude", "name": "Claude token", "logged_in": true, "token": 1, "expired": { "at": 2, "why": "agent" }, "usage": { "five_hour": 0.3 }, "usage_at": crate::look::now() }] }));
        h.app.acts.push(Act::Settings(crate::settings::Page::Accounts));
        h.settle();
        assert!(there(&h, "token 失效了，請更換") && there(&h, "剛剛"));
        h.click(Role::Button, "輸入 token");
        h.settle();
        assert!(there(&h, "在終端機執行 claude setup-token"));
        // Its name first: the token doesn't tell whose it is.
        h.type_text("Claude token");
        h.settle();
        assert!(there(&h, "已經有帳號用這個名稱了"));
        h.type_text(" 2");
        h.click(Role::PasswordInput, "Claude token");
        h.type_text("sk-ant-oat01-made-up");
        h.settle();
        let last = |h: &Harness<Window>, t: &str| h.app.sent.borrow().iter().rev().find(|m| m["t"] == t).cloned();
        h.click(Role::Button, "Save");
        h.settle();
        assert!(last(&h, "claude_token_save").is_none(), "not before it was tested");
        h.click(Role::Button, "Test");
        h.settle();
        let asked = last(&h, "claude_token_test").unwrap();
        assert_eq!(asked["token"], "sk-ant-oat01-made-up");
        h.app.model.apply(json!({ "t": "claude_token", "rid": asked["rid"], "ok": true, "error": null }));
        h.settle();
        assert!(there(&h, "✓ 可以用"));
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("token");
        }
        h.click(Role::Button, "Save");
        h.settle();
        let asked = last(&h, "claude_token_save").unwrap();
        assert!(asked["account"].is_null() && asked["name"] == "Claude token 2", "a new account: {asked}");
        h.app.model.apply(json!({ "t": "claude_token", "rid": asked["rid"], "saved": true, "file": false, "error": null }));
        h.settle();
        assert!(h.app.token.is_none() && !there(&h, "在終端機執行 claude setup-token"));
        h.click(Role::Button, "更換 token");
        h.settle();
        assert!(h.app.token.is_some() && there(&h, "在終端機執行 claude setup-token"));
        // Only its name changed: no token to test.
        h.type_text("!");
        h.settle();
        h.click(Role::Button, "Save");
        h.settle();
        let named = last(&h, "account_rename").unwrap();
        assert!(named["account"] == "k" && named["name"].as_str().is_some_and(|n| n.contains("Claude token") && n.contains('!')), "{named}");
        assert!(h.app.token.is_none());
    }

    #[test]
    fn what_the_settings_ask_is_over_them() {
        let mut h = sample();
        h.app.model.apply(json!({ "t": "accounts", "accounts": [{ "id": "k", "kind": "claude", "name": "work", "logged_in": true }] }));
        h.app.acts.push(Act::Settings(crate::settings::Page::Accounts));
        h.settle();
        h.click(Role::Button, "移除帳號");
        h.settle();
        h.click(Role::Button, "移除");
        h.settle();
        assert!(h.app.sent.borrow().iter().any(|m| m["t"] == "account_remove" && m["account"] == "k"), "the settings were in the way");
    }

    #[test]
    fn a_turn_that_begins_with_a_tool_says_whose_it_is() {
        let mut h = sample();
        let say = |h: &mut Harness<Window>, m: Value| h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": m }));
        for m in h.app.model.chats.get_mut("p").unwrap().members.iter_mut() {
            m.status = "tool".into();
        }
        say(&mut h, json!({ "id": "q", "seq": 20, "from": "you", "kind": "text", "text": "隨便給我一個 html" }));
        say(&mut h, json!({ "id": "w", "seq": 21, "from": "a", "kind": "tool", "turn": true, "name": "Write document", "summary": "「港口的一天」", "result": null, "ended": null }));
        say(&mut h, json!({ "id": "c", "seq": 22, "from": "b", "kind": "text", "turn": true, "text": "我會做一張明信片。" }));
        h.frame();
        let at = |h: &Harness<Window>, role, t: &str| h.all(role).iter().filter(|e| e.name() == Some(t) && e.rect().x > 300.0).map(|e| e.rect().y).fold(f32::MIN, f32::max);
        let (name, line, other) = (at(&h, Role::Label, "@claude"), at(&h, Role::Button, "Write document · 「港口的一天」"), at(&h, Role::Label, "我會做一張明信片。"));
        assert!(name < line && line < other && line - name < 60.0, "{name} {line} {other}");
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("turn");
        }
        // What it says next stays with it, over the other's.
        say(&mut h, json!({ "id": "w", "seq": 21, "from": "a", "kind": "tool", "turn": true, "name": "Write document", "result": "ok", "ended": 2 }));
        say(&mut h, json!({ "id": "x", "seq": 23, "from": "a", "kind": "text", "text": "做好了" }));
        h.frame();
        assert!(at(&h, Role::Label, "做好了") < at(&h, Role::Button, "跑了 1 個工具") && at(&h, Role::Button, "跑了 1 個工具") < at(&h, Role::Label, "我會做一張明信片。"));
        // A question of its is at the end, wherever its turn is.
        say(&mut h, json!({ "id": "y", "seq": 24, "from": "a", "kind": "permission", "state": "pending", "tool": "Bash", "summary": "ls" }));
        h.frame();
        assert!(at(&h, Role::Label, "@claude 想要使用 Bash") > at(&h, Role::Label, "我會做一張明信片。"));
    }

    #[test]
    fn a_message_has_its_menu() {
        let mut h = sample();
        h.advance(Duration::from_millis(600));
        let on = |h: &mut Harness<Window>, words: &str| {
            let r = h.find(Role::Label, words).unwrap().rect();
            h.secondary_click_at((r.x + 20.0, r.y + 6.0));
            h.advance(Duration::from_millis(600));
        };
        let theirs = "我會再測一次中文輸入。選字時按 Enter 只確認候選字，選完後再按才送出。";
        on(&mut h, theirs);
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("menu");
        }
        assert!(h.find(Role::MenuItem, "從這則重新開始（Rewind）").is_none(), "an agent's is not to begin from");
        h.click(Role::MenuItem, "引用回覆");
        h.advance(Duration::from_millis(600));
        assert_eq!(h.app.drafts["p"].text, "> ↩#5 @claude\n");
        on(&mut h, theirs);
        h.click(Role::MenuItem, "標記有疑慮");
        h.advance(Duration::from_millis(600));
        h.type_text("真的嗎");
        let d = h.app.drafts["p"].clone();
        assert_eq!(crate::composer::message("p", &d)["doubts"], json!([5]));
        assert_eq!(crate::composer::message("p", &Draft { text: "> ↩#51 @claude\n真的嗎".into(), ..d })["doubts"], Value::Null, "no longer quoted");
        on(&mut h, theirs);
        h.click(Role::MenuItem, "討論整則");
        h.advance(Duration::from_millis(600));
        assert_eq!(h.app.mat.about, Some(("5".into(), String::new())));
        assert!(h.find(Role::Label, "整則回覆").is_some());
        h.app.materials = None;
        h.advance(Duration::from_millis(600));
        on(&mut h, theirs);
        assert_eq!(h.click(Role::MenuItem, "複製整則").clipboard.as_deref(), Some(theirs));
        h.advance(Duration::from_millis(600));
        on(&mut h, theirs);
        h.click(Role::MenuItem, "封存到這裡");
        h.advance(Duration::from_millis(600));
        assert_eq!(h.app.recaps.asking.as_ref().unwrap().upto, Some(5));
        assert!(h.find(Role::Button, "封存").is_some());
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "recap_clear"), "asked first");
        h.click(Role::Button, "取消");
        h.advance(Duration::from_millis(600));
        // Not under an agent's hands.
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "thinking".into();
        h.advance(Duration::from_millis(600));
        on(&mut h, theirs);
        assert!(h.find(Role::MenuItem, "封存到這裡（等 @claude 做完）").is_some());
    }

    #[test]
    fn the_menu_beside_selected_words_is_a_line_each_in_english() {
        let mut h = sample();
        h.app.model.lang = Some("en".into());
        h.app.prefs.lang = "en".into();
        h.settle();
        h.double_click(Role::Label, "我會再測一次中文輸入。選字時按 Enter 只確認候選字，選完後再按才送出。");
        h.settle();
        let (a, b) = (h.find(Role::Label, "Quote and reply").unwrap().rect(), h.find(Role::Label, "Discuss this").unwrap().rect());
        let menu = h.app.selected.as_ref().unwrap().menu;
        picture(&mut h, "select-en");
        assert!((a.h - b.h).abs() < 1.0, "{a:?} {b:?}");
        assert!(a.w > 95.0 && a.right() + 20.0 < menu.right(), "whole, with room for its key: {a:?} {menu:?}");
    }

    #[test]
    fn words_selected_are_what_the_menu_is_about() {
        let mut h = sample();
        h.settle();
        let r = h.find(Role::Label, "我會再測一次中文輸入。選字時按 Enter 只確認候選字，選完後再按才送出。").unwrap().rect();
        h.double_click(Role::Label, "我會再測一次中文輸入。選字時按 Enter 只確認候選字，選完後再按才送出。");
        h.settle();
        let word = h.app.selected.clone().expect("selected").text;
        h.secondary_click_at((r.x + 20.0, r.y + 6.0));
        h.settle();
        assert!(h.app.selected.is_none(), "one menu, not two");
        h.click(Role::MenuItem, "引用選取的這段");
        h.settle();
        assert_eq!(h.app.drafts["p"].text, format!("> ↩#5 @claude\n> {word}\n"));
    }

    #[test]
    fn what_does_not_get_there_is_back_in_the_box() {
        let mut h = sample();
        h.settle();
        let say = |h: &mut Harness<Window>, t: &str| {
            h.type_text(t);
            h.key(Key::Enter);
            h.settle();
        };
        let text = |h: &Harness<Window>| h.app.drafts["p"].text.clone();
        let mine = |id: &str, seq: u64, t: &str| json!({ "id": id, "seq": seq, "from": "you", "kind": "text", "text": t });
        // Refused: with what was written since after it.
        say(&mut h, "第一則");
        assert_eq!((text(&h), h.app.on_way.len()), (String::new(), 1));
        h.type_text("之後");
        h.settle();
        h.app.give_back(0);
        assert_eq!(text(&h), "第一則\n\n之後");
        // It got there after all, and the box is as it was put back: taken out.
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": mine("6", 6, "第一則") }));
        assert!(!h.app.drafts.contains_key("p") && h.app.on_way.is_empty());
        h.settle();
        // The line drops: the chat, sent whole again, has one of two that say the same.
        h.app.mention.focus = true;
        h.settle();
        say(&mut h, "好");
        say(&mut h, "好");
        h.app.on_way.iter_mut().for_each(|s| s.lost = true);
        h.app.model.dropped();
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [mine("6", 6, "第一則"), mine("7", 7, "好")], "older": 5 } }));
        assert_eq!((text(&h).as_str(), h.app.on_way.len(), h.app.model.chats["p"].messages.len()), ("好", 0, 7));
    }

    #[test]
    fn a_message_sent_again_points_to_what_it_did() {
        let mut h = sample();
        let r = json!({ "kind": "doc", "id": "d1", "title": "選 A/B" });
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "6", "seq": 6, "from": "you", "kind": "text", "text": "看這份", "refs": [r], "asks": ["redo", "pick"] } }));
        h.settle();
        h.app.acts.push(Act::Rewind(Some(("p".into(), "6".into()))));
        h.settle();
        assert!(h.find(Role::Label, "選 A/B").is_some());
        h.key(Key::Enter);
        h.settle();
        let sent = h.app.sent.borrow().iter().find(|m| m["t"] == "ws_rewind").cloned().unwrap();
        assert_eq!((&sent["refs"], &sent["asks"], &sent["msg"]), (&json!([r]), &json!(["pick"]), &json!("6")));
        // Refused: it begins again from there still.
        h.app.give_back(0);
        assert_eq!((h.app.drafts["p"].refs.len(), h.app.rewinding.clone()), (1, Some(("p".into(), "6".into()))));
    }

    /// Reads the clipboard there is: `cargo test a_picture_is_pasted -- --ignored` with one on it.
    #[test]
    #[ignore = "needs a picture on the clipboard"]
    fn a_picture_is_pasted() {
        let mut h = sample();
        h.settle();
        h.shortcut(Shortcut::command('v'));
        h.settle();
        let sent = h.app.sent.borrow().iter().find(|m| m["t"] == "image_paste").cloned().expect("sent");
        assert!(sent["panel"] == "p" && sent["data"].as_str().is_some_and(|d| d.starts_with("iVBOR")));
        // As the daemon answers.
        h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": ["/x/images/shot.png"] }));
        h.settle();
        assert!(h.find(Role::Label, "shot.png").is_some() && h.app.drafts["p"].ready());
    }

    #[test]
    fn agents_named_in_messages_are_coloured() {
        let mut h = window(vec![msg("1", 1, "you", "text", "測試 @claude"), msg("2", 2, "a", "text", "@all 收到，寄到 me@claude.ai")]);
        h.settle();
        picture(&mut h, "named");
        let coloured = |id: &str| h.app.read[id].1.iter().flat_map(|b| match b { crate::markdown::Block::Para(r) => r.clone(), _ => vec![] }).filter(|r| r.color.is_some()).map(|r| r.text).collect::<Vec<_>>();
        assert_eq!((coloured("1"), coloured("2")), (vec!["@claude".to_string()], vec!["@all".to_string()]));
    }

    #[test]
    fn a_material_unfolds_to_the_end_of_the_panel_and_folds_again() {
        let dir = crate::sys::temp_dir().join(format!("rq-mat-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        crate::sys::fs::write(dir.join("a.csv"), "元件,結果\nTabs,\"通過, 快\"\n").unwrap();
        image::RgbImage::from_fn(400, 900, |x, y| image::Rgb([x as u8, y as u8, 120])).save(dir.join("b.png")).unwrap();
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        let art = |id: &str, kind: &str, target: String, title: &str| json!({ "id": id, "kind": kind, "target": target, "title": title, "by": "a", "updated": 1 });
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [msg("1", 1, "you", "text", "hi")],
            "artifacts": [art("x", "file", at("b.png"), "圖片"), art("y", "file", at("a.csv"), "表格"), art("z", "file", at("gone.md"), "不見的")],
            "threads": [{ "id": "t", "num": 1, "quote": "這段", "agent": "a", "status": "idle", "updated": 1, "messages": [{ "from": "a", "text": "回在這裡" }] }] } }));
        h.app.materials = Some(Tab::All);
        h.settle();
        picture(&mut h, "mat-list");
        let row = h.find(Role::Label, "表格").unwrap().rect();
        // What can be done with it, under the pointer: unfolded by none of it, and where it is then.
        let doors = |h: &Harness<Window>| ["引用到對話", "用系統的程式打開"].map(|n| h.find(Role::Button, n).map(|b| b.rect()));
        assert_eq!(doors(&h), [None, None]);
        h.move_to((row.x + 5.0, row.y + 5.0));
        h.settle();
        let there = doors(&h).map(Option::unwrap);
        picture(&mut h, "mat-over");
        h.move_to((there[1].x + 8.0, there[1].y + 8.0));
        h.settle();
        assert_eq!(doors(&h), there.map(Some), "still there on one of them");
        h.click(Role::Button, "引用到對話");
        h.settle();
        assert!(h.app.mat.nothing() && h.app.drafts["p"].files.len() == 1);
        h.move_to((400.0, 300.0));
        h.settle();
        assert_eq!(doors(&h), [None, None]);
        h.click(Role::Label, "表格");
        // On its way: higher than it was, not at the top yet.
        h.advance(crate::sys::time::Duration::from_millis(80));
        picture(&mut h, "mat-moving");
        h.settle();
        assert!(shows(&h, "通過, 快"));
        picture(&mut h, "mat-csv");
        let head = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("表格")).map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        assert!(head.y < row.y);
        let now = doors(&h).map(Option::unwrap);
        assert!((now[0].x - there[0].x).abs() < 1.0 && (now[1].x - there[1].x).abs() < 1.0, "{now:?} {there:?}");
        // The arrow stays the last of them.
        assert!(h.find(Role::Button, "收起").unwrap().rect().x > now[1].right());
        // A click on its head folds it, back to where it was.
        h.click_at((head.x + 5.0, head.y + 5.0));
        h.settle();
        assert!(!shows(&h, "通過, 快") && h.find(Role::Label, "表格").unwrap().rect().y == row.y);
        h.click(Role::Label, "圖片");
        for _ in 0..200 {
            h.frame();
            if h.find(Role::Image, "b.png").is_some() { break; }
            crate::sys::thread::sleep(Duration::from_millis(10));
        }
        h.settle();
        picture(&mut h, "mat-picture");
        assert!(h.find(Role::Image, "b.png").is_some());
        h.app.mat.show(Thing::Thread("t".into()));
        h.settle();
        assert!(shows(&h, "回在這裡"));
        h.app.mat.show(Thing::File("z".into()));
        h.settle();
        assert!(shows(&h, &format!("檔案不在了：{}", at("gone.md"))));
        crate::sys::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_material_is_saved_as_a_file_of_its_own() {
        let home = crate::sys::temp_dir().join(format!("rq-mat-save-{}", crate::sys::id()));
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [msg("1", 1, "you", "text", "hi")], "artifacts": [
            { "id": "x", "kind": "doc", "target": "d1", "title": "報告: 一/二", "by": "a" }, { "id": "y", "kind": "file", "target": "out/a.csv", "title": "表格", "by": "a" }] } }));
        h.app.materials = Some(Tab::Docs);
        h.settle();
        h.app.mat.show(Thing::Doc("d1".into()));
        // (Not until it is still: the wheel turns until the text is here.)
        for _ in 0..40 {
            h.advance(Duration::from_millis(50));
        }
        picture(&mut h, "mat-save");
        h.click(Role::Button, "另存新檔");
        h.settle();
        assert!(h.app.web.saving.contains_key("d1") && h.app.sent.borrow().iter().any(|m| m["t"] == "doc_get" && m["doc"] == "d1"));
        // Its own text, by its title. (With a home, a daemon is looked for there: only for as long.)
        let comes = |h: &mut Harness<Window>, html: &str| {
            h.app.home = home.clone();
            h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": html }));
            h.frame();
            (h.app.home, h.app.daemon, h.app.away) = (PathBuf::new(), None, None);
            h.settle();
        };
        comes(&mut h, "<p>好</p>");
        assert_eq!(crate::sys::fs::read_to_string(home.join("cpui-docs/d1.save/報告- 一-二.html")).unwrap(), "<p>好</p>");
        assert!(h.app.web.saving.is_empty());
        // Several at once, a document among them: it is waited for.
        h.app.mat.clear();
        h.settle();
        h.click(Role::Label, "選取");
        h.settle();
        h.click(Role::Label, "全選");
        h.settle();
        h.click(Role::Label, "儲存");
        h.settle();
        assert_eq!((h.app.mat.saving.len(), h.app.mat.waits.len()), (1, 1));
        comes(&mut h, "<p>二</p>");
        assert_eq!((h.app.mat.saving.len(), h.app.mat.waits.len()), (2, 0));
        crate::sys::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn several_documents_are_chosen_and_quoted_or_taken_off_at_once() {
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        let names = ["a.png", "b.png", "c.md", "d.json", "e.rs", "f.mp4"];
        let mut all: Vec<_> = names.iter().map(|n| json!({ "id": n, "kind": "file", "target": format!("out/{n}"), "title": format!("檔 {}", &n[..1]), "by": "a" })).collect();
        all.push(json!({ "id": "x", "kind": "doc", "target": "x", "title": "報告", "by": "a" }));
        let state = |all: &[Value]| json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [msg("1", 1, "you", "text", "hi")], "artifacts": all } });
        h.app.model.apply(state(&all));
        h.app.materials = Some(Tab::Docs);
        h.settle();
        let on = |h: &Harness<Window>| h.app.mat.chosen(&h.app.model.chats["p"]);
        h.click(Role::Label, "選取");
        h.settle();
        assert!(shows(&h, "選取項目") && on(&h).is_empty());
        // A press chooses one and opens nothing; another lets go of it.
        h.click(Role::CheckBox, "檔 e");
        h.click(Role::CheckBox, "檔 c");
        h.settle();
        assert_eq!(on(&h), ["檔 e", "檔 c"]);
        assert!(shows(&h, "已選 2 項") && h.app.mat.nothing());
        picture(&mut h, "mat-picking");
        h.click(Role::CheckBox, "檔 e");
        h.settle();
        assert_eq!(on(&h), ["檔 c"]);
        // Held and moved, all it passes; back again, those let go of are as they were.
        let mid = |h: &Harness<Window>, n: &str| { let r = h.find(Role::CheckBox, n).unwrap().rect(); (r.x + 10.0, r.y + r.h / 2.0) };
        let (from, far, near) = (mid(&h, "報告"), mid(&h, "檔 d"), mid(&h, "檔 f"));
        h.press_at(from);
        h.frame();
        h.move_to(far);
        h.frame();
        assert_eq!(on(&h), ["報告", "檔 f", "檔 e", "檔 d", "檔 c"]);
        h.move_to(near);
        h.frame();
        h.release_at(near);
        h.settle();
        assert_eq!(on(&h), ["報告", "檔 f", "檔 c"]);
        // Only those listed count.
        h.click(Role::Label, "圖片");
        h.settle();
        assert!(shows(&h, "選取項目"));
        h.click(Role::Label, "全選");
        h.settle();
        assert_eq!(on(&h), ["檔 b", "檔 a"]);
        h.click(Role::Label, "取消全選");
        h.settle();
        assert!(on(&h).is_empty());
        let chip = h.all(Role::Label).iter().filter(|e| e.name() == Some("全部")).map(|e| e.rect()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((chip.x + 3.0, chip.y + 3.0));
        h.settle();
        assert_eq!(on(&h), ["報告", "檔 f", "檔 c"]);
        h.app.model.theme = Some(Some("default-dark".into()));
        h.settle();
        picture(&mut h, "mat-picking-dark");
        // Taken off the list only once said yes to.
        h.click(Role::Label, "移除");
        h.settle();
        picture(&mut h, "mat-picking-sure");
        assert!(h.app.sure.0 == "從清單移除 3 項？" && h.find(Role::Button, "取消").is_some() && h.app.sent.borrow().iter().all(|m| m["t"] != "output_remove"));
        h.click(Role::Button, "取消");
        h.settle();
        assert_eq!(on(&h).len(), 3);
        h.click(Role::Label, "引用");
        h.settle();
        assert!(!h.app.mat.picking);
        let d = &h.app.drafts["p"];
        assert_eq!((d.files.as_slice(), &d.refs[0]["id"]), (["out/c.md".to_string(), "out/f.mp4".into()].as_slice(), &json!("x")));
        h.click(Role::Label, "選取");
        h.settle();
        h.click(Role::CheckBox, "檔 a");
        h.settle();
        h.click(Role::Label, "移除");
        h.settle();
        h.click(Role::Button, "移除");
        h.settle();
        let gone: Vec<Value> = h.app.sent.borrow().iter().filter(|m| m["t"] == "output_remove").cloned().collect();
        assert_eq!(gone, [json!({ "t": "output_remove", "panel": "p", "id": "a.png" })]);
        all.remove(0);
        h.app.model.apply(state(&all));
        h.settle();
        assert!(!h.app.mat.picking && !shows(&h, "檔 a"));
        // One pressed with Ctrl begins it, and with Shift all to the next are chosen.
        h.hold_command(true);
        h.click(Role::Label, "檔 f");
        h.hold_command(false);
        h.settle();
        assert_eq!(on(&h), ["檔 f"]);
        h.hold_shift(true);
        h.click(Role::CheckBox, "檔 c");
        h.hold_shift(false);
        h.settle();
        assert_eq!(on(&h), ["檔 f", "檔 e", "檔 d", "檔 c"]);
        // Escape ends it too, and a card opens as ever.
        h.key(Key::Escape);
        h.settle();
        assert!(!h.app.mat.picking);
        h.click(Role::Label, "檔 b");
        h.settle();
        assert!(!h.app.mat.nothing());
    }

    #[test]
    fn a_picture_sent_opens_beside_the_chat_and_from_there_whole() {
        let dir = crate::sys::temp_dir().join(format!("rq-sent-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::from_fn(900, 500, |x, y| image::Rgb([x as u8, y as u8, 120])).save(dir.join("shot.png")).unwrap();
        let path = dir.join("shot.png").to_string_lossy().into_owned();
        let mut m = msg("1", 1, "you", "text", "看這張");
        m["files"] = json!([path]);
        let mut h = window(vec![m]);
        let until = |h: &mut Harness<Window>, name: &str| {
            for _ in 0..200 {
                h.frame();
                if h.find(Role::Image, name).is_some() { break; }
                crate::sys::thread::sleep(Duration::from_millis(10));
            }
            h.settle();
            h.find(Role::Image, name).unwrap().rect()
        };
        let small = until(&mut h, &path);
        h.click(Role::Image, &path);
        h.settle();
        let beside = until(&mut h, "shot.png");
        picture(&mut h, "sent-beside");
        // In the panel at the right: the chat is there, its picture too.
        assert!(beside.x > h.app.mat.left() && beside.w > small.w && h.find(Role::Button, "放大（+）").is_none());
        assert!(h.find(Role::Image, &path).is_some() && shows(&h, "PNG"));
        h.click(Role::Image, "shot.png");
        h.settle();
        assert!(h.find(Role::Button, "放大（+）").is_some());
        h.key(Key::Escape);
        h.settle();
        h.click(Role::Button, "收起");
        h.settle();
        assert!(h.app.mat.nothing() && h.find(Role::Image, "shot.png").is_none());
        crate::sys::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn polls_are_a_card_each_until_one_is_unfolded() {
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        let poll = |id: &str, num: u64, status: &str, votes: &[usize]| json!({ "id": id, "num": num, "question": format!("題目{num}"), "options": ["選項甲", "選項乙"], "voters": ["a", "b", "c"], "status": status,
            "votes": votes.iter().zip(["a", "b", "c"]).map(|(o, v)| json!({ "voter": v, "option": o, "reason": "理由" })).collect::<Vec<_>>() });
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [msg("1", 1, "you", "text", "hi")],
            "polls": [poll("x", 1, "closed", &[1, 1, 0]), poll("y", 2, "closed", &[0, 1]), poll("z", 3, "open", &[0]), poll("w", 4, "closed", &[])] } }));
        h.app.materials = Some(Tab::Polls);
        h.settle();
        picture(&mut h, "polls-cards");
        for about in ["已結束 · B 勝出（2 票）", "已結束 · A、B 平手（各 1 票）", "進行中 · 1/3 已投", "已結束 · 沒有人投票"] {
            assert!(shows(&h, about), "{about}");
        }
        assert!(!shows(&h, "選項甲"));
        h.click(Role::Label, "題目1");
        h.settle();
        assert!(shows(&h, "選項甲") && shows(&h, "選項乙"));
        picture(&mut h, "polls-open");
        h.click(Role::Button, "收起");
        h.settle();
        assert!(!shows(&h, "選項甲"));
    }

    #[test]
    fn files_are_marked_by_their_kind_and_pictures_are_listed_apart() {
        let mut h = window(vec![msg("1", 1, "you", "text", "hi")]);
        let names = ["a.png", "b.JPG", "c.heic", "d.md", "e.json", "f.mp4", "g.mp3", "h.rs", "i.cs", "j.csv", "k.pdf", "l.zip", "m.txt", "NOTICE"];
        let mut all: Vec<_> = names.iter().map(|n| json!({ "id": n, "kind": "file", "target": format!("out/{n}"), "title": format!("檔 {}", &n[..1]), "by": "a" })).collect();
        all.push(json!({ "id": "x", "kind": "doc", "target": "x", "title": "報告", "by": "a" }));
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [msg("1", 1, "you", "text", "hi")], "artifacts": all } }));
        h.app.materials = Some(Tab::Docs);
        h.settle();
        picture(&mut h, "mat-kinds");
        for kind in ["PNG", "JPG", "HEIC", "MD", "JSON", "MP4", "RS"] {
            h.app.mat.search = kind.into();
            h.settle();
            assert!(shows(&h, kind), "{kind}");
        }
        h.app.mat.search.clear();
        h.settle();
        assert!(shows(&h, "圖片") && shows(&h, "3") && shows(&h, "12"));
        h.click(Role::Label, "圖片");
        h.settle();
        picture(&mut h, "mat-pictures");
        assert!(shows(&h, "檔 a") && shows(&h, "檔 b") && shows(&h, "檔 c") && !shows(&h, "檔 d") && !shows(&h, "報告"));
        h.click(Role::Label, "檔案");
        h.settle();
        assert!(!shows(&h, "檔 a") && shows(&h, "報告"));
        // The chip, and one whose name ends in nothing.
        assert_eq!(h.all(Role::Label).iter().filter(|e| e.name() == Some("檔案")).count(), 2);
        // Its card says the same once it is unfolded.
        h.app.model.theme = Some(Some("default-dark".into()));
        h.settle();
        picture(&mut h, "mat-files");
        h.app.mat.show(Thing::File("e.json".into()));
        h.settle();
        assert_eq!(h.all(Role::Label).iter().filter(|e| e.name() == Some("JSON")).count(), 2);
    }

    #[test]
    fn a_turn_the_pointer_is_on_tells_what_ran_it_and_what_it_took() {
        let mut m = msg("2", 2, "a", "text", "第一段字。");
        m["turn"] = true.into();
        m["usage"] = json!({ "input": 44_000, "output": 1_000, "cost_usd": 0.5, "started": 1_000, "ended": 124_000, "model": "claude-opus-5-6-20260101" });
        let mut h = window(vec![msg("1", 1, "you", "text", "問"), m, msg("3", 3, "a", "tool", ""), msg("4", 4, "a", "text", "最後一段字。")]);
        h.app.model.accounts = Some(vec![serde_json::from_value(json!({ "id": "claude-default", "kind": "claude", "name": "工作" })).unwrap()]);
        h.app.model.chats.get_mut("p").unwrap().members[0].kind = "claude".into();
        h.settle();
        let told = |h: &Harness<Window>| h.all(Role::Label).iter().filter_map(|e| e.name().map(String::from)).find(|n| n.starts_with("opus 5.6 · "));
        assert_eq!(told(&h), None);
        // On its words, and on the last of them, below its tools.
        for words in ["第一段字。", "最後一段字。"] {
            let at = h.find(Role::Label, words).unwrap().rect();
            h.move_to((at.x + 20.0, at.y + 8.0));
            h.settle();
            let t = told(&h).unwrap();
            assert!(t.starts_with("opus 5.6 · 工作 · ") && t.ends_with(" · 2m 3s · 45k tokens · $0.50"), "{t}");
        }
        picture(&mut h, "turn-about");
        h.move_to((700.0, 660.0));
        h.settle();
        assert_eq!(told(&h), None, "not from the box");
    }

    #[test]
    fn folds_and_the_materials_slide() {
        let mut h = Harness::with(Setup::new().size(1280, 820).motion(true).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), sample().app);
        h.settle();
        let top = |h: &Harness<Window>| h.find(Role::Label, "Agents").unwrap().rect().y;
        let open = top(&h);
        h.click(Role::Label, "Agents");
        h.advance(Duration::from_millis(80));
        let half = top(&h);
        h.settle();
        assert!(open < half && half < top(&h), "{open} {half} {}", top(&h));
        h.app.materials = Some(Tab::All);
        h.advance(Duration::from_millis(80));
        let at = |h: &Harness<Window>| h.find(Role::Label, "素材").map(|e| e.rect().x);
        let half = at(&h).unwrap();
        picture(&mut h, "mat-slide");
        h.settle();
        let there = at(&h).unwrap();
        assert!(half > there + 20.0, "{half} {there}");
        h.click(Role::Button, "關閉素材");
        h.advance(Duration::from_millis(80));
        assert!(at(&h).unwrap() > there, "on its way out");
        h.settle();
        assert!(at(&h).is_none());
    }

    #[test]
    fn the_sidebar_is_never_narrower_than_its_buttons() {
        let mut h = sample();
        h.app.bare = true;
        h.app.prefs.side = 220.0;
        h.settle();
        let r = h.all(Role::Label).iter().filter(|e| e.name() == Some("專案")).count();
        let folder = h.app.prefs.side;
        picture(&mut h, "side-narrow");
        assert!(folder >= 280.0 && r > 0, "{folder}");
    }

    #[test]
    fn a_subagent_turned_back_before_it_ran_is_none_and_no_failure() {
        let agent = |id: &str, seq: u64, what: &str, result: &str, bad: bool| {
            let mut m = msg(id, seq, "a", "tool", "");
            (m["name"], m["summary"], m["result"], m["is_error"], m["sub"]) = ("Agent".into(), what.into(), result.into(), bad.into(), json!({ "tools": 0, "done": true, "report": result }));
            m
        };
        let late = "PreToolUse:Agent hook error: Not run yet: the human follows your to-do list, and you haven't updated it for over two minutes.";
        let mut m = msg("2", 2, "a", "text", "派人看。");
        m["turn"] = true.into();
        let mut h = window(vec![
            msg("1", 1, "you", "text", "做"), m,
            agent("3", 3, "標準審查", late, true),
            agent("4", 4, "規格審查", "看過了", false),
            agent("5", 5, "相容審查", &format!("{}{late}", "x".repeat(200)), true),
        ]);
        let calm = |h: &mut Harness<Window>| drop(h.advance(Duration::from_millis(600)));
        calm(&mut h);
        // (What only quotes those words, further on, did fail.)
        assert!(h.app.lines["p"].1.contains(&Row::Subs(vec![3, 4])) && h.app.lines["p"].1.contains(&Row::Tools(vec![2])));
        for words in ["2 個 subagent", "1 個失敗", "1 個完成"] {
            assert!(shows(&h, words), "{words}");
        }
        h.click(Role::Button, "跑了 1 個工具");
        calm(&mut h);
        assert!(shows(&h, "沒有執行") && shows(&h, "標準審查") && !shows(&h, late), "why, when opened");
        picture(&mut h, "held-back");
    }

    #[test]
    fn the_subagents_of_a_turn_have_a_line_each_and_open() {
        let t = 1_766_000_000_000u64;
        let agent = |id: &str, seq: u64, what: &str, result: Value, sub: Value| {
            let mut m = msg(id, seq, "a", "tool", "");
            (m["name"], m["summary"], m["detail"], m["result"], m["sub"]) = ("Agent".into(), what.into(), format!("{what}，寫下在哪一行。").into(), result, sub);
            (m["ts"], m["ended"]) = (t.into(), Value::Null);
            m
        };
        let call = |i: u64, name: &str, what: &str| json!({ "id": format!("c{i}"), "name": name, "summary": what, "ts": t + i * 1000, "ended": t + i * 1000 + 1200 });
        let mut m = msg("2", 2, "a", "text", "我分三路去查，查完再動手。");
        m["turn"] = true.into();
        let mut bad = call(7, "Read", "missing.rs");
        (bad["is_error"], bad["result"]) = (true.into(), "File does not exist.".into());
        let mut done: Vec<Value> = (1..7).map(|i| call(i, "Grep", &format!("第{i}次"))).collect();
        done.push(bad);
        let mut now = call(1, "Read", "panelDrag.tsx");
        now["ended"] = Value::Null;
        let mut asking = call(1, "Bash", "sqlite3 state.db .schema");
        (asking["ended"], asking["ask"]) = (Value::Null, "q".into());
        let mut ask = msg("7", 7, "a", "permission", "");
        (ask["request_id"], ask["state"], ask["tool"], ask["summary"]) = ("q".into(), "pending".into(), "Bash".into(), "sqlite3 state.db .schema".into());
        let mut h = window(vec![
            msg("1", 1, "you", "text", "做"), m,
            agent("3", 3, "找分頁列的寫法", "回來了".into(), json!({ "tools": 7, "done": true, "ended": t + 42_000, "report": "分頁列在 view.rs 的 bar()。", "calls": done })),
            // In the background: its call came back at once.
            agent("4", 4, "找拖曳的寫法", "Async agent launched successfully.".into(), json!({ "tools": 1, "calls": [now] })),
            agent("5", 5, "確認舊版資料格式", Value::Null, json!({ "tools": 1, "calls": [asking] })),
            msg("6", 6, "a", "tool", ""), ask,
        ]);
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "thinking".into();
        let calm = |h: &mut Harness<Window>| drop(h.advance(Duration::from_millis(600)));
        calm(&mut h);
        assert!(h.app.lines["p"].1.contains(&Row::Subs(vec![2, 3, 4])) && h.app.lines["p"].1.contains(&Row::Tools(vec![5])));
        for words in ["3 個 subagent", "1 個等你", "1 個進行中", "1 個完成", "完成 · 42s", "Read panelDrag.tsx", "等你同意"] {
            assert!(shows(&h, words), "{words}");
        }
        assert!(!shows(&h, "第6次"));
        h.click(Role::Label, "找分頁列的寫法");
        calm(&mut h);
        assert!(!shows(&h, "第6次") && shows(&h, "分頁列在 view.rs 的 bar()。"), "what it told back; the rest when asked for");
        assert!(!shows(&h, "找分頁列的寫法，寫下在哪一行。"));
        h.click(Role::Button, "交代了什麼");
        calm(&mut h);
        assert!(shows(&h, "找分頁列的寫法，寫下在哪一行。"));
        h.click(Role::Button, "跑了 7 個工具（1 個失敗）");
        calm(&mut h);
        assert!(shows(&h, "第6次") && !shows(&h, "第2次") && shows(&h, "File does not exist."));
        picture(&mut h, "subagents");
        h.click(Role::Button, "顯示前面 2 個（共 7 個）");
        calm(&mut h);
        assert!(shows(&h, "第1次"));
        h.scroll_at((700.0, 300.0), 0.0, -3000.0);
        calm(&mut h);
        // Another opened: the one that was is shut.
        h.scroll_at((700.0, 300.0), 0.0, 3000.0);
        calm(&mut h);
        h.click(Role::Label, "確認舊版資料格式");
        calm(&mut h);
        assert!(!shows(&h, "第6次") && shows(&h, "還沒回報"));
        h.click(Role::Label, "確認舊版資料格式");
        calm(&mut h);
        picture(&mut h, "subagents-shut");
        // All folded, what waits for the human is still told.
        h.click(Role::Label, "3 個 subagent");
        calm(&mut h);
        assert!(!shows(&h, "找拖曳的寫法") && shows(&h, "1 個等你"));
        // Its agent stopped with it at work.
        h.click(Role::Label, "3 個 subagent");
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "idle".into();
        calm(&mut h);
        assert!(shows(&h, "1 個已停止"));
    }

    #[test]
    fn tools_at_work_can_be_opened() {
        let mut m = msg("2", 2, "a", "text", "我來做。");
        m["turn"] = true.into();
        let mut call = msg("3", 3, "a", "tool", "");
        (call["result"], call["ended"]) = (Value::Null, Value::Null);
        let mut done = msg("4", 4, "a", "tool", "");
        (done["name"], done["summary"], done["result"]) = ("Read".into(), "x.rs".into(), "裡面的字".into());
        let mut h = window(vec![msg("1", 1, "you", "text", "做"), m, done, call]);
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "thinking".into();
        let calm = |h: &mut Harness<Window>, ms: u64| drop(h.advance(crate::sys::time::Duration::from_millis(ms)));
        calm(&mut h, 600);
        assert!(!shows(&h, "裡面的字"));
        h.click(Role::Button, "Bash · ls · 第 2 個");
        calm(&mut h, 600);
        assert!(!shows(&h, "裡面的字") && shows(&h, "x.rs"), "a line each");
        h.click(Role::Label, "x.rs");
        calm(&mut h, 600);
        assert!(shows(&h, "裡面的字"));
    }

    #[test]
    fn what_an_agent_thought_is_a_line_under_its_name_and_tools_are_the_latest_five() {
        let mut m = msg("2", 2, "a", "think", "");
        (m["turn"], m["live"], m["ts"]) = (true.into(), true.into(), 1_766_000_000_000u64.into());
        m["steps"] = json!([{ "text": "先看**舊版**怎麼畫。", "start": 1_766_000_000_000u64, "end": 1_766_000_004_000u64 }, { "text": "第一段\n\n再補回那一行。", "start": 1_766_000_009_000u64 }]);
        m["usage"] = json!({ "input": 44_000, "output": 1_000, "model": "claude-opus-5-6" });
        let tool = |i: u64| {
            let mut t = msg(&i.to_string(), i, "a", "tool", "");
            (t["summary"], t["detail"], t["result"]) = (format!("ls {i}").into(), format!("看第 {i} 個\n\nls {i}").into(), format!("第 {i} 個的結果").into());
            (t["ts"], t["ended"]) = ((1_766_000_005_000 + i).into(), (1_766_000_007_300 + i).into());
            t
        };
        let mut all = vec![msg("1", 1, "you", "text", "做"), m, msg("3", 3, "a", "text", "我來看。")];
        all.extend((4..12).map(tool));
        (all[10]["is_error"], all[10]["result"]) = (true.into(), "找不到檔案".into());
        let mut h = window(all);
        let set = |h: &mut Harness<Window>, s: &str| h.app.model.chats.get_mut("p").unwrap().members[0].status = s.into();
        let calm = |h: &mut Harness<Window>| drop(h.advance(Duration::from_millis(600)));
        set(&mut h, "thinking");
        calm(&mut h);
        assert_eq!(h.app.lines["p"].1[1..], [Row::Name(1), Row::Think { at: 1, calls: (3..11).collect(), plans: vec![] }, Row::Text { at: 2, head: false }, Row::Tools((3..11).collect()), Row::End(2)]);
        h.get(Role::Button, "思考中…");
        assert!(shows(&h, "再補回那一行。"), "the newest of it");
        assert!(!h.output().repaint, "nothing moves while it works: each frame draws the whole window");
        picture(&mut h, "think-live");
        h.click(Role::Button, "跑了 8 個工具（1 個失敗）");
        calm(&mut h);
        assert!(!shows(&h, "ls 6") && shows(&h, "ls 7") && shows(&h, "ls 11") && shows(&h, "找不到檔案") && !shows(&h, "第 7 個的結果"));
        h.click(Role::Label, "ls 7");
        calm(&mut h);
        assert!(shows(&h, "第 7 個的結果"));
        picture(&mut h, "tools-lines");
        h.click(Role::Button, "顯示前面 3 個（共 8 個）");
        calm(&mut h);
        assert!(shows(&h, "ls 4"));
        h.scroll_at((700.0, 300.0), 0.0, 3000.0);
        calm(&mut h);
        h.click(Role::Button, "收起");
        set(&mut h, "waiting_permission");
        h.settle();
        set(&mut h, "idle");
        h.settle();
        assert!(!shows(&h, "ls 4") && !shows(&h, "再補回那一行。"));
        h.click(Role::Button, "想了 2 段 · 4s");
        h.settle();
        assert!(shows(&h, "先看舊版怎麼畫。") && shows(&h, "→ Bash ls 4") && shows(&h, "#3"), "its words' own number, not its thought's");
        let at = h.find(Role::Label, "我來看。").unwrap().rect();
        h.move_to((at.x + 10.0, at.y + 8.0));
        h.settle();
        assert!(h.all(Role::Label).iter().any(|e| e.name().is_some_and(|n| n.starts_with("opus 5.6") && n.ends_with("45k tokens"))));
        picture(&mut h, "think-open");
    }

    #[test]
    fn the_five_spells_most_used_come_first_and_the_rest_when_asked_for() {
        let mut h = sample();
        h.app.model.spells = ["甲", "乙", "丙", "丁", "戊", "己", "庚"].iter().map(|n| crate::model::Spell { name: n.to_string(), prompt: format!("說明{n}。第二句"), ..Default::default() }).collect();
        h.app.model.apply(json!({ "t": "recent_chats", "chats": [], "spells": { "庚": 9, "丙": 2 } }));
        h.settle();
        h.click(Role::Button, "請 agent 寫成文件，或排成待辦、流程");
        h.settle();
        let there = |h: &Harness<Window>| ["甲", "乙", "丙", "丁", "戊", "己", "庚"].iter().filter(|n| h.find(Role::Label, n).is_some()).copied().collect::<String>();
        assert_eq!(there(&h), "甲乙丙丁庚");
        let y = |h: &Harness<Window>, n: &str| h.find(Role::Label, n).unwrap().rect().y;
        assert!(y(&h, "庚") < y(&h, "丙") && y(&h, "丙") < y(&h, "甲"));
        assert!(h.find(Role::Label, "說明庚。").is_some());
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("spells");
        }
        h.click(Role::Button, "更多指令（2）…");
        h.settle();
        assert_eq!(there(&h), "甲乙丙丁戊己庚");
        // A search looks through them all.
        h.key(Key::Escape);
        h.settle();
        h.click(Role::Button, "請 agent 寫成文件，或排成待辦、流程");
        h.settle();
        assert_eq!(there(&h), "甲乙丙丁庚", "few again");
        h.type_text("己");
        h.settle();
        assert_eq!(h.find(Role::Label, "說明己。").is_some(), true);
        // Cast, it counts at once.
        h.click(Role::Label, "說明己。");
        h.settle();
        // The keyboard is the box's again.
        h.type_text("做");
        h.key(Key::Enter);
        h.settle();
        assert_eq!(h.app.model.spell_uses.get("己"), Some(&1));
    }

    #[test]
    fn a_picture_in_the_box_is_seen_and_taken_off_by_its_cross() {
        let dir = crate::sys::temp_dir().join(format!("rq-box-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.png").to_string_lossy().into_owned();
        image::RgbImage::from_fn(400, 200, |x, y| image::Rgb([x as u8, y as u8, 120])).save(&path).unwrap();
        let mut h = sample();
        h.settle();
        h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": [&path, "/x/notes.md", "/x/gone.png"] }));
        let shown = |h: &Harness<Window>| h.find(Role::Image, &path).is_some() && h.find(Role::Label, "gone.png").is_some();
        for _ in 0..200 {
            h.frame();
            if shown(&h) { break; }
            crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(10));
        }
        h.settle();
        assert!(shown(&h) && h.find(Role::Label, "notes.md").is_some());
        assert!(h.find(Role::Label, "shot.png").is_none());
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("box-picture");
        }
        let r = h.find(Role::Image, &path).unwrap().rect();
        h.click_at((r.right() - 9.0, r.y + 9.0));
        h.settle();
        assert_eq!(h.app.drafts["p"].files, ["/x/notes.md", "/x/gone.png"]);
        crate::sys::fs::remove_dir_all(&dir).ok();
    }

    /// A picture pasted and Enter at once: the daemon hasn't let it in yet.
    #[test]
    fn a_message_waits_for_the_files_it_was_sent_with() {
        let mut h = sample();
        h.settle();
        let ask = |h: &mut Harness<Window>, n: usize| {
            h.app.acts.push(Act::Send(json!({ "t": "files_grant", "panel": "p", "paths": vec!["/x/a.png"; n] })));
        };
        let came = |h: &mut Harness<Window>, paths: Value| {
            // The daemon is out of the window while its messages are taken in: sent then, it is lost.
            let n = h.app.sent.borrow().len();
            h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": paths }));
            assert_eq!(h.app.sent.borrow().len(), n);
            h.settle();
        };
        let say = |h: &mut Harness<Window>, t: &str| {
            h.type_text(t);
            h.key(Key::Enter);
            h.settle();
        };
        let sent = |h: &Harness<Window>| -> Vec<Value> { h.app.sent.borrow().iter().filter(|m| m["t"] == "ws_send").map(|m| json!([m["text"], m["files"]])).collect() };
        // In the frame it is asked in, or later; a second one written meanwhile stays behind it.
        ask(&mut h, 1);
        say(&mut h, "看圖");
        say(&mut h, "還有");
        assert_eq!((sent(&h).len(), h.app.drafts["p"].text.as_str()), (0, ""));
        // One asked after them is not theirs.
        ask(&mut h, 1);
        h.settle();
        came(&mut h, json!(["/x/a.png"]));
        assert_eq!(sent(&h), [json!(["看圖", ["/x/a.png"]]), json!(["還有", null])]);
        came(&mut h, json!(["/x/b.png"]));
        assert_eq!((sent(&h).len(), &h.app.drafts["p"].files), (2, &vec!["/x/b.png".to_string()]));
        h.app.drafts.clear();
        // Two sent up from a browser for two boxes of a chat, the second there first.
        let card = format!("p{}b", crate::cards::OF);
        for (to, id) in [("p", 7), (card.as_str(), 8)] {
            h.app.letting.entry(to.into()).or_default().push_back(1);
            h.app.letters.entry(real(to).into()).or_default().push_back(Letter { to: to.into(), id, came: None });
        }
        h.app.came(card.clone(), 8, vec!["/x/two.png".into()]);
        assert!(!h.app.drafts.contains_key(&card), "it waits for the one before it");
        h.app.came("p".into(), 7, vec!["/x/one.png".into()]);
        assert_eq!((&h.app.drafts["p"].files[..], &h.app.drafts[&card].files[..]), (&["/x/one.png".to_string()][..], &["/x/two.png".to_string()][..]));
        h.app.drafts.clear();
        // One given up on comes after all: not for the message that waits for another.
        let up = |h: &mut Harness<Window>, to: &str, id| {
            h.app.letting.entry(to.into()).or_default().push_back(1);
            h.app.letters.entry(real(to).into()).or_default().push_back(Letter { to: to.into(), id, came: None });
        };
        let before = sent(&h).len();
        up(&mut h, "p", 10);
        say(&mut h, "等新的");
        h.app.came("p".into(), 9, vec!["/x/late.png".into()]);
        came(&mut h, json!(["/x/old.png"]));
        h.settle();
        assert_eq!((sent(&h).len(), &h.app.drafts["p"].files[..]), (before, &["/x/late.png".to_string(), "/x/old.png".into()][..]));
        h.app.drafts.clear();
        // It waits too long: what came after it, for another box, is handed out.
        up(&mut h, "p", 12);
        say(&mut h, "第二則");
        h.app.came("p".into(), 12, vec!["/x/second.png".into()]);
        up(&mut h, &card, 11);
        h.app.came(card.clone(), 11, vec!["/x/b.png".into()]);
        assert!(!h.app.drafts.contains_key(&card));
        let at = h.app.on_way.iter().position(|s| s.held()).unwrap();
        h.app.on_way[at].at = std::time::Instant::now().checked_sub(Duration::from_secs(31)).unwrap();
        h.app.got(json!({ "t": "none" }));
        assert_eq!((h.app.drafts["p"].text.as_str(), &h.app.drafts["p"].files[..]), ("等新的\n\n第二則", &["/x/second.png".to_string()][..]));
        assert_eq!(h.app.drafts[&card].files, ["/x/b.png"]);
        assert_eq!(sent(&h).len(), before);
        h.app.on_way.clear();
        h.app.drafts.clear();
        h.settle();
        // A picture alone.
        ask(&mut h, 1);
        h.settle();
        h.key(Key::Enter);
        h.settle();
        came(&mut h, json!(["/x/c.png"]));
        assert_eq!(sent(&h).last(), Some(&json!(["", ["/x/c.png"]])));
        // Not all of them came: not sent without.
        ask(&mut h, 2);
        say(&mut h, "兩張");
        came(&mut h, json!(["/x/d.png"]));
        assert_eq!((sent(&h).len(), h.app.drafts["p"].text.as_str(), h.app.drafts["p"].files.len()), (3, "兩張", 1));
        h.app.drafts.clear();
        // Refused, and what comes after is not kept waiting.
        h.app.on_way.clear();
        ask(&mut h, 1);
        say(&mut h, "一");
        say(&mut h, "二");
        h.app.refused();
        assert_eq!((sent(&h).len(), h.app.drafts["p"].text.as_str(), h.app.on_way.len()), (3, "一\n\n二", 0));
        h.app.drafts.clear();
        h.settle();
        say(&mut h, "好");
        assert_eq!(sent(&h).len(), 4);
        // The line drops while one waits: it never left.
        ask(&mut h, 1);
        say(&mut h, "斷線");
        h.app.on_way.iter_mut().for_each(|s| s.lost = true);
        h.app.letting.clear();
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [{ "id": "9", "seq": 9, "from": "you", "kind": "text", "text": "斷線" }], "older": 5 } }));
        assert!(h.app.drafts["p"].text.contains("斷線") && sent(&h).len() == 4);
    }

    #[test]
    fn a_spell_alone_is_not_sent() {
        let mut h = sample();
        h.app.drafts.insert("p".into(), Draft { spells: vec![Spell { name: "s".into(), ..Default::default() }], ..Default::default() });
        h.settle();
        assert!(!h.app.drafts["p"].ready());
        h.key(Key::Enter);
        h.settle();
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "ws_send") && h.app.drafts["p"].spells.len() == 1);
    }

    #[test]
    fn a_file_is_kept_whole_or_as_it_was() {
        let home = crate::sys::temp_dir().join(format!("cpui-prefs-{}", crate::sys::id()));
        assert!(keep(&home.join("cpui.json"), b"x").is_err());
        crate::sys::fs::create_dir_all(&home).unwrap();
        keep(&home.join("cpui.json"), b"{}").unwrap();
        assert_eq!(crate::sys::fs::read_dir(&home).unwrap().count(), 1);
        crate::sys::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_chat_begins_again_from_a_message_once_it_is_sent() {
        let mut h = sample();
        h.settle();
        h.type_text("寫到一半");
        h.settle();
        let again = |h: &mut Harness<Window>| {
            let r = h.find(Role::Label, "切換聊天時，未送出的文字要怎麼處理？").unwrap().rect();
            h.secondary_click_at((r.x + 20.0, r.y + 6.0));
            h.settle();
            h.click(Role::MenuItem, "從這則重新開始（Rewind）");
            h.settle();
        };
        again(&mut h);
        assert_eq!(h.app.drafts["p"].text, "切換聊天時，未送出的文字要怎麼處理？");
        assert!(h.find(Role::Label, "送出後，從這裡開始的訊息都會被刪除").is_some() && h.find(Role::Label, "這則和之後的 2 則訊息會被刪除 · 檔案變更不會復原").is_some());
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("rewind");
        }
        h.key(Key::Escape);
        h.settle();
        assert_eq!((h.app.drafts["p"].text.as_str(), h.app.rewinding.is_none()), ("寫到一半", true), "what was written is back");
        again(&mut h);
        h.type_text("！");
        h.key(Key::Enter);
        h.settle();
        let sent = h.app.sent.borrow().iter().find(|m| m["t"] == "ws_rewind").cloned().unwrap();
        assert_eq!((sent["msg"].as_str(), sent["text"].as_str()), (Some("3"), Some("切換聊天時，未送出的文字要怎麼處理？！")));
        assert!(h.app.rewinding.is_none() && !h.app.sent.borrow().iter().any(|m| m["t"] == "ws_send"));
    }

    /// What the daemon says for the Dashboard, with something of everything.
    fn with_reports(h: &mut Harness<Window>) {
        let now = crate::look::now();
        let day = 86_400_000u64;
        let sum = |t: u64, c: f64| json!({ "tokens": t, "cost": c, "unpriced": t / 2, "turns": 41, "cache_rate": 0.83 });
        let used = |key: &str, srv: &str, calls: u64, fails: u64| json!({ "key": key, "name": key, "srv": srv, "calls": calls, "fails": fails, "refused": 2, "rate": if calls > 0 { Some(1.0 - fails as f64 / calls as f64) } else { None }, "views": 3, "refs": 4, "hits": 5, "tok": calls * 240, "last": now - day, "cats": if fails > 0 { json!({ "exit": fails, "timeout": 1 }) } else { json!({}) }, "errs": if fails > 0 { json!([{ "at": now - 9_000_000, "err": "error: test failed", "cat": "exit", "who": "claude", "chat": "p", "chat_title": "dev", "msg": "2" }]) } else { json!([]) }, "who": [["claude", 30], ["you", 4]], "daily": [[4, 1], [9, 0], [0, 0], [12, 3], [6, 0], [2, 0], [7, 1]] });
        let tree = |path: &str, state: &str, why: &str| json!({ "path": path, "branch": if state == "gone" { None } else { Some("feat/x") }, "head": "abc1234", "used": now - 9 * day, "bytes": 2_300_000_000u64, "build": 1_900_000_000u64, "merged": state == "free", "state": state, "why": why });
        let mistake = |id: u64, group: &str, category: &str, model: &str, lesson: &str| json!({ "project": "s", "project_name": "Recursion", "id": id.to_string(), "at": now - id * day / 2, "chat": "p", "chat_title": "dev", "chat_open": true, "alias": "claude", "kind": "task_back", "text": "沒有先跑測試就說完成", "model": model, "lesson": lesson, "group": group, "category": category, "msgs": [12] });
        let help = |n: u64, failed: u64| json!({ "n": n, "answered": n - failed, "failed": failed, "cancelled": 0, "fresh": n * 58_000, "cached": n * 2_100_000, "ms": n * 154_000, "each": { "fresh": 29_000 * n, "ms": 31_000 * n } });
        let asked = |msg: &str, sort: &str, state: &str, to: &str, text: &str| json!({ "at": now - 7_200_000, "panel": "p", "msg": msg, "title": "dev", "open": msg != "3", "from": "claude", "to": to, "sort": sort, "text": text, "state": state, "fresh": 88_000, "cached": 2_456_000, "ms": if state == "failed" { 0 } else { 246_000 } });
        let team = json!({ "all": help(9, 1), "own": { "fresh": 910_000, "cached": 48_000_000, "ms": 5_400_000 },
            "sorts": [{ "sort": "check", "sum": help(6, 1) }, { "sort": "make", "sum": help(2, 0) }, { "sort": "", "sum": help(1, 0) }],
            "agents": [{ "name": "codex", "kind": "codex", "sum": help(5, 1) }, { "name": "claude3", "kind": "claude", "sum": help(4, 0) }],
            "series": (0..7).map(|i| json!({ "at": now - (6 - i) * day, "by": { "claude": ([0, 1, 0, 2, 0, 1, 0][i as usize]), "codex": ([0, 0, 1, 1, 0, 2, 1][i as usize]) } })).collect::<Vec<_>>(),
            "list": [asked("1", "check", "answered", "codex", "請審查我寫好的改動，只讀，不要改檔"), asked("2", "make", "answering", "claude3", "把設定頁缺的補上"), asked("3", "", "failed", "codex", "請複看剛補的三項")] });
        for m in [
            json!({ "t": "accounts", "accounts": [{ "id": "x", "kind": "claude", "name": "工作", "email": "a@example.com", "logged_in": true, "usage": { "five_hour": 0.32, "seven_day": 0.81 }, "resets": { "five_hour": now / 1000 + 8000, "seven_day": now / 1000 - 60 }, "usage_at": now - 120_000 }, { "id": "y", "kind": "codex", "name": "個人", "email": null, "logged_in": true, "usage": { "five_hour": 0.55 } }] }),
            json!({ "t": "usage_report", "days": 7, "session": null, "now": now, "bucket": "day", "total": sum(12_400_000, 3.2), "prev": sum(9_000_000, 2.0), "asked": 24, "per_msg": 516_000,
                "series": (0..7).map(|i| json!({ "at": now - (6 - i) * day, "by": { "claude": 900_000 * (i + 1), "codex": 400_000 * (7 - i) } })).collect::<Vec<_>>(),
                "chats": [{ "panel": "p", "title": "dev", "place": "Recursion", "open": true, "asked": 20, "per_msg": 400_000, "context": 0.62, "why": ["context", "everyone"], "sum": sum(9_000_000, 3.2) }, { "panel": "gone", "title": "舊的聊天", "place": "", "open": false, "asked": 4, "per_msg": null, "context": null, "why": [], "sum": { "tokens": 120, "cost": 0.0, "unpriced": 0, "turns": 1, "cache_rate": 0.2 } }],
                "models": [{ "model": "opus-5.6", "turns": 30, "avg_in": 300_000, "avg_out": 2400, "avg_ms": 42_000, "cost_per_turn": 0.1, "priced": 12, "sum": sum(1, 0.0) }, { "model": "?codex", "turns": 11, "avg_in": 90_000, "avg_out": 900, "avg_ms": null, "cost_per_turn": null, "priced": 0, "sum": sum(1, 0.0) }],
                "top": [{ "panel": "p", "msg": "m", "text": "把設定頁缺的補上，然後跑一次全部的測試", "title": "dev", "place": "Recursion", "open": true, "to": [], "turns": 6, "tokens": 2_100_000, "cost": 0.0, "unpriced": 1, "why": [{ "k": "everyone" }, { "k": "relay", "n": 3 }, { "k": "tools", "n": 41 }] }],
                "team": team }),
            json!({ "t": "stats_report", "days": 7, "session": null, "runs": "all", "kinds": { "cli": [used("cargo", "", 120, 31), used("git", "", 80, 0)], "mcp": [used("chat_read", "recursion", 40, 1)], "skill": [used("dataviz", "", 3, 0)], "know": [used("架構筆記", "", 6, 0)] } }),
            json!({ "t": "git_report", "days": 7, "projects": [{ "id": "s", "name": "Recursion", "git": true, "repo": "/src/recursion", "trunk": "main", "commits": 34, "agent": 28, "files": 120, "add": 8210, "del": 1402, "daily": [[4, 3, 900, 100, 12], [0, 0, 0, 0, 0], [8, 8, 2000, 300, 30], [6, 5, 1200, 400, 20], [3, 3, 700, 100, 9], [9, 6, 3000, 402, 40], [4, 3, 410, 100, 9]], "top": [["ui/src/App.tsx", 9, 300, 120]], "recent": [{ "hash": "3e8bad2", "at": now - 3_600_000, "subject": "CPUI window: add an agent", "agent": true, "add": 900, "del": 120, "n": 9, "files": [["src/join.rs", 206, 0]] }, { "hash": "603fb76", "at": now - day, "subject": "Release 0.1.39", "agent": false, "add": 4, "del": 4, "n": 2, "files": [["package.json", 1, 1]] }], "trees": [tree("/src/wt/free", "free", ""), tree("/src/wt/dirty", "dirty", "{\"changed\":3,\"untracked\":1}"), tree("/src/wt/gone", "gone", "")] }, { "id": "t", "name": "筆記", "git": false }] }),
            json!({ "t": "memory_stats", "project": null, "mistakes": [mistake(1, "驗證", "沒跑測試", "opus-5.6", ""), mistake(2, "驗證", "沒看畫面", "opus-5.6", "L"), mistake(3, "驗證", "沒跑測試", "gpt-6.3", ""), mistake(5, "範圍", "改太多", "opus-5.6", ""), mistake(7, "", "", "", "")], "lessons": [{ "project": "s", "id": "L", "label": "L7", "at": now - 4 * day, "when": "說完成之前", "off": false, "group": "驗證", "category": "沒跑測試" }] }),
        ] {
            h.app.model.apply(m);
        }
    }

    #[test]
    fn a_question_on_welcome_goes_to_those_ticked_and_opens_its_chat() {
        let mut h = sample();
        with_reports(&mut h);
        h.settle();
        h.click(Role::Label, "歡迎");
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some(WELCOME));
        assert!(h.find(Role::Button, "新 window").is_none(), "a page has no tabs");
        h.type_text("比較一下");
        h.settle();
        h.click(Role::Label, "everyone（2 位）");
        h.settle();
        let codex = h.all(Role::Label).iter().filter(|x| x.name() == Some("@codex")).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((codex.x + 5.0, codex.y + 5.0));
        h.settle();
        assert_eq!(h.app.prefs.welcome_off, ["y"]);
        h.key(Key::Escape);
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Button, "送出");
        h.frame();
        let sent = h.app.sent.borrow()[0].clone();
        assert_eq!((&sent["t"], &sent["text"], &sent["agents"]), (&json!("home_chat"), &json!("比較一下"), &json!([{ "kind": "claude", "alias": "claude", "account": "x" }])));
        assert!(h.app.ask.sending);
        // Its answer can come before the chat is listed.
        h.app.model.apply(json!({ "t": "home_chat", "panel": "q" }));
        h.app.follow();
        assert_eq!(h.app.open.as_deref(), Some(WELCOME));
        h.app.model.apply(with_home());
        h.app.follow();
        assert_eq!((h.app.open.as_deref(), h.app.ask.text.as_str(), h.app.ask.sending), (Some("q"), "", false));
        h.app.model.apply(json!({ "t": "ws_state", "panel": "q", "ws": { "messages": [], "members": [] } }));
        h.settle();
        h.click(Role::Button, "上一頁");
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some(WELCOME));
    }

    /// The chat p, and one of Home's.
    fn with_home() -> Value {
        json!({ "t": "state", "state": { "theme": "claude-dark", "panels": { "p": { "kind": "workspace", "title": "dev" }, "q": { "kind": "workspace", "title": "比較一下" }, "w": { "kind": "welcome" } }, "sessions": [{ "id": "home", "name": "Home", "home": true, "windows": [{ "id": "hw", "root": { "panel": "w" } }, { "id": "hq", "root": { "panel": "q" } }] }, { "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } })
    }

    #[test]
    fn homes_chats_are_under_welcome_or_alone_in_chat_mode() {
        let mut h = sample();
        h.app.model.apply(with_home());
        h.settle();
        let there = |h: &Harness<Window>, name: &str| h.find(Role::Label, name).is_some();
        assert!(there(&h, "比較一下") && !there(&h, "Home"), "not a project of its own");
        h.click(Role::Button, "收合 Home 的聊天");
        h.settle();
        assert!(!there(&h, "比較一下") && h.app.open.as_deref() == Some("p"), "folding opens nothing");
        h.app.prefs.flat = true;
        h.app.model.apply(json!({ "t": "recent_chats", "chats": [{ "panel": "q", "ts": crate::look::now() }] }));
        h.settle();
        assert!(there(&h, "今天") && there(&h, "比較一下") && !there(&h, "新增專案"));
        h.app.prefs.flat = false;
        h.app.sent.borrow_mut().clear();
        h.settle();
        h.click(Role::Button, "Home 的更多");
        h.settle();
        h.click(Role::MenuItem, "新聊天");
        h.settle();
        assert_eq!(*h.app.sent.borrow(), [json!({ "t": "window_create", "session": "home", "kind": "workspace", "from": null })]);
    }

    #[test]
    fn with_no_chat_at_all_welcome_is_shown() {
        let mut w = Window::new(PathBuf::new(), true);
        w.follow();
        assert!(w.open.is_none(), "nothing known yet");
        w.model.apply(json!({ "t": "state", "state": { "panels": {}, "sessions": [] } }));
        w.follow();
        assert_eq!(w.open.as_deref(), Some(WELCOME));
    }

    #[test]
    fn the_dashboard_asks_for_each_pick_and_acts_only_on_a_yes() {
        let mut h = sample();
        h.settle();
        h.app.sent.borrow_mut().clear();
        // What it waits for moves until it comes.
        let calm = |h: &mut Harness<Window>| drop(h.advance(Duration::from_secs(2)));
        h.click(Role::Label, "總覽");
        calm(&mut h);
        assert!(h.find(Role::Label, "更新中…").is_some());
        let asked = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["t"] != "accounts_list").map(|m| (m["t"].as_str().unwrap().to_string(), m["days"].as_u64().unwrap_or(0))).collect::<Vec<_>>();
        assert_eq!(asked(&h), [("usage_report".into(), 7)]);
        with_reports(&mut h);
        h.settle();
        assert!(h.find(Role::Label, "12.4M").is_some());
        assert_eq!(asked(&h).len(), 1, "once");
        assert!(h.find(Role::Label, "更新中…").is_none());
        h.click(Role::Label, "30 天");
        calm(&mut h);
        assert_eq!(asked(&h)[1], ("usage_report".into(), 30));
        assert!(h.find(Role::Label, "12.4M").is_none(), "not the week's numbers");
        h.click(Role::Label, "7 天");
        // A tab that was kept, and is there no more.
        h.app.prefs.dash.tab = "project".into();
        calm(&mut h);
        assert_eq!(h.app.prefs.dash.tab, "usage");
        h.shortcut(Shortcut::command(','));
        h.app.page("儲存空間");
        h.app.sent.borrow_mut().clear();
        calm(&mut h);
        assert!(asked(&h).contains(&("git_report".into(), 1)), "{:?}", asked(&h));
        with_reports(&mut h);
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Button, "釋放");
        h.settle();
        assert!(h.app.sent.borrow().is_empty(), "asks first");
        h.click(Role::Button, "取消");
        h.settle();
        assert!(h.app.sent.borrow().is_empty());
        h.click(Role::Button, "釋放");
        h.settle();
        let yes = h.all(Role::Button).iter().filter(|b| b.name() == Some("釋放")).map(|b| b.rect()).last().unwrap();
        h.click_at((yes.x + yes.w / 2.0, yes.y + yes.h / 2.0));
        calm(&mut h);
        assert_eq!(h.app.sent.borrow().iter().map(|m| (m["t"].as_str().unwrap().to_string(), m["path"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>(), [("worktree_release".into(), "/src/wt/free".into()), ("git_report".into(), String::new())]);
        h.key(Key::Escape);
        h.settle();
        // A chat of the list opens.
        // Not the sidebar's.
        let tab = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("用量")).map(|e| e.center()).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        h.click_at(tab);
        calm(&mut h);
        with_reports(&mut h);
        h.settle();
        h.click(Role::Label, "400k");
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("p"));
    }

    /// The Dashboard's numbers from a daemon of its own (JOIN: its home).
    #[test]
    #[ignore]
    fn pages() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let mut h = Harness::with(Setup::new().size(1280, 820).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), Window::new(home.into(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            for _ in 0..3000 {
                h.frame();
                if f(&h.app) {
                    return;
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
            }
            panic!("{what}: {:?}", h.app.model.error);
        };
        until(&mut h, "projects", &|w| w.open.is_some());
        assert!(h.app.model.home.is_some(), "Home is known");
        h.app.open(crate::home::DASHBOARD);
        until(&mut h, "usage", &|w| w.model.reports.usage.is_some());
        h.settle();
        h.assert_snapshot("real-usage");
        for (tab, name) in [("工具與資料", "real-tools"), ("錯誤", "real-errors")] {
            h.click(Role::Label, tab);
            until(&mut h, tab, &|w| match name { "real-tools" => w.model.reports.stats.is_some(), _ => w.model.reports.mistakes.is_some() });
            h.settle();
            h.assert_snapshot(name);
            assert!(h.find(Role::Label, "更新中…").is_none(), "{tab} could be read");
        }
        assert!(h.app.model.error.is_none());
    }

    /// Knowledge with a daemon and copies of real recaps (run-scratch.sh).
    #[test]
    #[ignore = "needs a scratch daemon"]
    fn books_for_real() {
        let (home, p) = (std::env::var("JOIN").unwrap(), std::env::var("PANEL").unwrap());
        assert!(home.contains("scratch"), "never one in use");
        let mut h = Harness::with(Setup::new().size(1440, 860).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), Window::new(home.into(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            for _ in 0..2000 {
                h.frame();
                if f(&h.app) {
                    return;
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
            }
            panic!("{what}: {:?}", h.app.model.error);
        };
        until(&mut h, "projects", &|w| w.open.is_some());
        h.app.open(&p);
        until(&mut h, "chat", &|w| w.model.chats.get(&p).is_some_and(|c| c.messages.len() == 6));
        // Put away up to a message, read, and put back.
        h.app.acts.push(Act::Archive { panel: p.clone(), upto: Some(4) });
        h.settle();
        h.click(Role::Button, "封存");
        until(&mut h, "put away", &|w| w.model.chats[&p].recaps.len() == 1);
        assert_eq!(h.app.model.chats[&p].messages.first().map(|m| m.seq), Some(5));
        until(&mut h, "recaps", &|w| w.model.books.recaps.there(&p).is_some_and(|r| r.iter().any(|r| r.chat == p)));
        h.settle();
        h.assert_snapshot("real-recaps");
        let id = h.app.model.chats[&p].recaps[0].id;
        h.app.acts.push(Act::Recap { panel: p.clone(), id, at: Some(2) });
        let name = format!("{p}/{id}");
        until(&mut h, "its messages", &|w| w.model.books.messages.there(&name).is_some_and(|m| m.len() == 4));
        h.settle();
        h.assert_snapshot("real-read");
        h.click(Role::Button, "關閉回顧");
        h.settle();
        h.click(Role::Button, "還原到聊天：卡片會拿掉，總結也一起拿掉");
        until(&mut h, "put back", &|w| w.model.chats[&p].messages.len() == 6 && w.model.chats[&p].recaps.is_empty());
        // A long one of another chat, and the Wiki.
        let long = h.app.model.books.recaps.there(&p).unwrap().iter().max_by_key(|r| r.count).map(|r| r.id).unwrap();
        h.app.acts.push(Act::Recap { panel: p.clone(), id: long, at: None });
        let name = format!("{p}/{long}");
        until(&mut h, "a long one", &|w| w.model.books.messages.there(&name).is_some_and(|m| m.len() > 1000));
        h.settle();
        let t = crate::sys::time::Instant::now();
        (0..20).for_each(|_| drop(h.frame()));
        println!("a frame of the reader: {:?}", t.elapsed() / 20);
        h.assert_snapshot("real-reader");
        let (r, w) = (h.find(Role::Button, "關閉回顧").unwrap().rect(), 1440.0);
        assert!(r.x + r.w < (w + 1100.0) / 2.0, "long commands leave the pane as wide as it is: {r:?}");
        h.click(Role::Button, "關閉回顧");
        h.settle();
        h.app.know.chip = "decisions".into();
        let wiki = format!("{}/{p}", h.app.project_of(&p).unwrap().id);
        until(&mut h, "the Wiki", &|w| w.model.books.wikis.there(&wiki).is_some_and(|w| w.items.len() > 50));
        h.settle();
        h.click(Role::Button, "打開 Wiki");
        h.settle();
        h.assert_snapshot("real-wiki");
        h.click(Role::Button, "關閉 Wiki");
        h.settle();
        // The page: a note made, changed, thrown away and gone.
        h.app.open(crate::home::KNOWLEDGE);
        until(&mut h, "knowledge", &|w| w.model.books.knowledge.there("").is_some());
        h.settle();
        h.assert_snapshot("real-knowledge");
        h.click(Role::Button, "新增");
        h.settle();
        h.click(Role::Label, "一段 Markdown");
        h.settle();
        h.type_text("發版");
        h.click(Role::Button, "儲存");
        let note = |w: &Window| w.model.books.knowledge.there("").and_then(|k| k.items.iter().find(|i| i.name == "發版").cloned());
        until(&mut h, "kept", &|w| note(w).is_some());
        h.settle();
        assert!(h.find(Role::Button, "儲存").is_none());
        h.click(Role::Button, "刪除");
        until(&mut h, "thrown away", &|w| note(w).is_some_and(|i| i.deleted > 0));
        h.settle();
        h.click(Role::Button, "永久刪除");
        h.settle();
        let r = h.all(Role::Button).into_iter().rfind(|b| b.name() == Some("永久刪除")).unwrap().rect();
        h.click_at((r.x + 8.0, r.y + 8.0));
        until(&mut h, "gone", &|w| note(w).is_none());
        assert!(h.app.model.error.is_none());
    }

    fn with_settings(h: &mut Harness<Window>) {
        for m in [
            json!({ "t": "state", "state": { "theme": "claude-dark", "tools_off": ["codex.reasoning"], "future": 1,
                "spells": [{ "id": "doc", "name": "Doc", "prompt": "Write this as a document", "later": true }, { "id": "debate", "name": "Debate", "prompt": "", "action": "debate" }, { "id": "swarm", "name": "Swarm", "prompt": "Lead this as a swarm", "action": "swarm", "hidden": true }],
                "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "cwd": "/src/recursion", "prompt": "Rust", "mcp": ["m"], "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }),
            json!({ "t": "models", "kind": "claude", "models": [{ "value": "", "label": "預設模型", "efforts": [] }, { "value": "opus", "label": "Opus 5.6", "description": "最強", "efforts": ["low", "high"], "default_effort": "high" }] }),
            json!({ "t": "accounts", "accounts": [{ "id": "x", "kind": "claude", "name": "工作", "email": "a@example.com", "plan": "Max", "logged_in": true, "usage": { "five_hour": 0.32, "seven_day": 0.81 } }, { "id": "y", "kind": "codex", "logged_in": false }] }),
            json!({ "t": "models", "kind": "codex", "models": [{ "value": "gpt", "label": "GPT-6.3", "efforts": [] }] }),
            json!({ "t": "library", "kind": "skill", "items": [{ "name": "code-review", "description": "看一個 PR 哪裡有問題", "from": "/a", "changed": true }, { "name": "dataviz", "description": "畫圖表之前先讀", "own": true }], "found": [{ "name": "archify", "path": "/x/archify", "vendor": "claude", "description": "畫架構圖", "state": "new" }] }),
            json!({ "t": "library", "kind": "rule", "items": [], "found": [] }),
            json!({ "t": "mcp_state", "servers": { "gh": { "command": "npx", "args": ["-y", "server-github"], "env": { "KEY": null } }, "m": { "url": "https://example.com/mcp", "from": "codex" } }, "status": { "gh": { "state": "failed", "error": "程式結束了，沒有回應", "at": 1 }, "m": { "state": "ok", "tools": 12, "at": 1 } }, "found": [{ "name": "files", "from": "claude", "server": { "command": "files-mcp" }, "state": "new" }] }),
            json!({ "t": "guides", "session": "s", "found": [{ "path": "CLAUDE.md", "lines": 42 }, { "path": "docs/AGENTS.md", "lines": 9 }], "picks": ["CLAUDE.md"] }),
            json!({ "t": "daemon_info", "version": "0.1.39", "protocol": 7, "pid": 42, "home": "/home/me/.recursion", "exe": "/usr/bin/recursiond", "started": 1_766_000_000_000u64 }),
        ] {
            h.app.model.apply(m);
        }
    }

    #[test]
    fn what_an_agent_has_in_its_context_is_read_as_it_is_scrolled_to() {
        let mut h = sample();
        with_settings(&mut h);
        // One that hasn't begun has the row too, and says so.
        let id = h.app.model.chats["p"].members[0].id.clone();
        h.app.open_gear("p", Some(Spot::Agent(id)));
        h.settle();
        h.click(Role::Label, "Context");
        h.advance(Duration::from_millis(600));
        assert!(h.find(Role::Label, "它在這裡還沒開始對話。傳一則訊息給它，回覆後就看得到。").is_some());
        h.app.sent.borrow_mut().clear();
        let id = {
            let m = &mut h.app.model.chats.get_mut("p").unwrap().members[0];
            (m.status, m.context_used, m.context_window, m.cli_session_id) = ("idle".into(), 40, 100, "x".into());
            m.id.clone()
        };
        let asked = |h: &Harness<Window>| h.app.sent.borrow().iter().filter(|m| m["t"] == "context_read").map(|m| m["from"].as_u64().unwrap()).collect::<Vec<_>>();
        let page = |h: &mut Harness<Window>, mark: &str, from: usize, n: usize, total: usize| {
            let req = h.app.sent.borrow().iter().rev().find(|m| m["t"] == "context_read").unwrap()["req"].clone();
            let kinds = ["system", "tools", "skills", "hidden", "sent", "thought", "call", "result", "said", ""];
            let pieces: Vec<Value> = (from..from + n).map(|i| json!({ "k": kinds[i % 10], "n": if i % 10 == 6 { "Bash" } else { "" }, "t": format!("piece {i}\n[Recursion] a note only it sees\n{}", "一行 words ".repeat(20)) })).collect();
            h.app.model.apply(json!({ "t": "context_text", "panel": "p", "member": id, "req": req, "mark": mark, "from": from, "total": total, "pieces": pieces }));
            h.settle();
        };
        h.app.open_gear("p", Some(Spot::Agent(id.clone())));
        h.settle();
        h.click(Role::Label, "Context");
        h.advance(Duration::from_millis(600));
        assert_eq!(asked(&h), [0], "asked for once, while it is on its way");
        page(&mut h, "m", 0, 30, 60);
        picture(&mut h, "context");
        assert!(h.find(Role::Label, "System prompt").is_some() && h.find(Role::Label, "@claude · 40%").is_some());
        assert_eq!(asked(&h), [0], "the rest only when it is scrolled to");
        for _ in 0..40 {
            h.scroll_at((1100.0, 500.0), 0.0, 600.0);
            h.settle();
        }
        picture(&mut h, "context-down");
        assert_eq!(asked(&h), [0, 30]);
        page(&mut h, "m", 30, 30, 60);
        h.settle();
        assert_eq!(asked(&h), [0, 30]);
        // It went on: what is new comes too; compacted, it is another one from its start.
        h.app.model.chats.get_mut("p").unwrap().members[0].context_used = 45;
        h.settle();
        assert_eq!(asked(&h), [0, 30, 60]);
        page(&mut h, "other", 0, 2, 2);
        assert!(h.find(Role::Label, "System prompt").is_some());
        assert_eq!(asked(&h), [0, 30, 60]);
        // Drawn while the daemon is away, it is asked for once it is back.
        h.app.model.dropped();
        h.app.away = Some("…".into());
        h.settle();
        assert_eq!(asked(&h), [0, 30, 60]);
        h.app.away = None;
        h.settle();
        assert_eq!(asked(&h), [0, 30, 60, 0]);
        page(&mut h, "other", 0, 2, 2);
        // Another conversation isn't shown with what was of the last.
        let late = h.app.sent.borrow().iter().rev().find(|m| m["t"] == "context_read").unwrap()["req"].clone();
        h.app.model.chats.get_mut("p").unwrap().members[0].cli_session_id = "y".into();
        h.settle();
        h.app.model.apply(json!({ "t": "context_text", "panel": "p", "member": id, "req": late, "mark": "other", "from": 0, "total": 1, "pieces": [{ "k": "system", "t": "the last one's" }] }));
        h.settle();
        assert!(h.find(Role::Label, "System prompt").is_none());
        assert_eq!(asked(&h), [0, 30, 60, 0, 0]);
        // An older daemon doesn't know of it.
        h.app.model.apply(json!({ "t": "error", "msg": "bad message: unknown variant `context_read`, expected one of `x`" }));
        h.settle();
        assert!(h.app.model.error.is_none() && h.find(Role::Label, "這個聊天所在的 Recursion 比較舊，更新後才看得到。").is_some());
        assert_eq!(asked(&h).len(), 5);
    }

    #[test]
    fn who_is_here_is_told_seen_to_and_added_to() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.model.accounts.as_mut().unwrap()[1].logged_in = true;
        {
            let c = h.app.model.chats.get_mut("p").unwrap();
            for (m, (status, used)) in c.members.iter_mut().zip([("thinking", 5), ("idle", 37)]) {
                (m.status, m.context_used, m.context_window) = (status.into(), used, 100);
                m.cli_session_id = "x".into();
            }
        }
        let open = |h: &mut Harness<Window>| {
            h.advance(Duration::from_millis(600));
            h.click_at((1000.0, 779.0));
            h.advance(Duration::from_millis(600));
        };
        open(&mut h);
        assert!(h.find(Role::Label, "思考中").is_some() && h.find(Role::Label, "Context 37%").is_some());
        assert!(h.find(Role::Label, "Agent").is_some() && h.find(Role::Label, "Claude").is_none());
        picture(&mut h, "who");
        h.app.sent.borrow_mut().clear();
        h.click(Role::Button, "停止它");
        h.advance(Duration::from_millis(600));
        h.click(Role::Label, "Context 37%");
        h.advance(Duration::from_millis(600));
        assert_eq!(h.app.sent.borrow()[0]["t"], "ws_stop_agent");
        assert_eq!(h.app.mat.set.path, [Spot::Agent(h.app.model.chats["p"].members[1].id.clone())], "its settings");
        let mut h = sample();
        with_settings(&mut h);
        h.app.model.accounts.as_mut().unwrap()[1].logged_in = true;
        open(&mut h);
        h.click(Role::Label, "Agent");
        h.advance(Duration::from_millis(600));
        picture(&mut h, "who-add");
        h.app.sent.borrow_mut().clear();
        h.click(Role::Label, "Codex");
        h.advance(Duration::from_millis(600));
        assert_eq!((h.app.sent.borrow()[0]["t"].clone(), h.app.sent.borrow()[0]["account"].clone()), (json!("ws_add_agent"), json!("y")));
        h.key(Key::Escape);
        open(&mut h);
        h.click(Role::Label, "Agent");
        h.advance(Duration::from_millis(600));
        h.click(Role::Label, "自己選帳號、模型、權限…");
        h.advance(Duration::from_millis(600));
        assert!(h.app.mat.set.join.is_some() && h.app.mat.set.path == [Spot::Add]);
    }

    #[test]
    fn an_agent_is_added_from_a_form_in_the_settings() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.model.accounts.as_mut().unwrap()[1].logged_in = true;
        h.click(Role::Button, "聊天設定（Ctrl+Shift+,）");
        h.settle();
        assert!(h.find(Role::Label, "切換聊天時，未送出的文字要怎麼處理？").is_some(), "the chat is still there beside it");
        picture(&mut h, "gear");
        h.app.open_gear("p", Some(Spot::Add));
        h.settle();
        assert!(h.find(Role::Button, "加入 @claude2").is_some(), "a name no one has");
        h.click(Role::Label, "種類");
        h.settle();
        assert!(h.find(Role::MenuItemCheckBox, "本機模型").is_none(), "no local server: that kind can't be picked");
        h.click(Role::MenuItemCheckBox, "Codex");
        h.settle();
        picture(&mut h, "gear-add");
        h.click(Role::Label, "每次都問");
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Button, "加入 @codex2");
        h.settle();
        assert_eq!(*h.app.sent.borrow(), [json!({ "t": "ws_add_agent", "panel": "p", "kind": "codex", "alias": "codex2", "model": null, "account": "y", "mode": "ask", "effort": null, "prompt": "" })]);
        // It couldn't be: said there, the form as it was filled in.
        h.app.model.error = Some("找不到 codex 程式。".into());
        h.app.told_off();
        h.settle();
        assert!(h.find(Role::Label, "沒有加成功：找不到 codex 程式。你選的都還在，可以再按一次。").is_some());
        h.click(Role::Button, "加入 @codex2");
        h.settle();
        h.app.model.apply(json!({ "t": "ws_member", "panel": "p", "member": { "id": "c", "alias": "codex2", "kind": "codex", "status": "idle", "mode": "ask" } }));
        h.settle();
        assert!(h.app.mat.set.join.is_none() && h.app.mat.set.path.is_empty() && h.find(Role::Label, "@codex2").is_some(), "back to the list, where it is");
        h.app.open_gear("p", Some(Spot::Add));
        h.settle();
        assert!(h.find(Role::Button, "加入 @codex3").is_some(), "starts from the last one");
    }

    #[test]
    fn a_chat_and_an_agent_have_their_say_on_the_extras() {
        use crate::extras::Kind;
        let mut h = sample();
        with_settings(&mut h);
        h.app.open_gear("p", None);
        h.settle();
        assert_eq!(h.all(Role::Label).iter().filter(|x| x.name() == Some("開了 1 個")).count(), 2, "the project's server and file");
        h.app.open_gear("p", Some(Spot::Extra(None, Kind::Mcp)));
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Switch, "m");
        h.click(Role::Switch, "gh");
        h.settle();
        assert_eq!(h.app.sent.borrow()[0]["settings"]["mcp"], json!({ "m": false }));
        assert_eq!(h.app.sent.borrow()[1]["settings"]["mcp"], json!({ "m": false, "gh": true }), "the one before it stays");
        assert!(h.find(Role::Label, "已存，下一則開始生效").is_some());
        h.app.model.apply(json!({ "t": "ws_settings", "panel": "p", "settings": { "name": "dev", "rules": "", "mcp": { "m": false } } }));
        // Its agent follows it, and says otherwise for itself.
        h.app.open_gear("p", Some(Spot::Extra(Some("a".into()), Kind::Mcp)));
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Switch, "m");
        h.settle();
        assert_eq!((&h.app.sent.borrow()[0]["t"], &h.app.sent.borrow()[0]["mcp"]), (&json!("ws_agent_settings"), &json!({ "m": true })));
        picture(&mut h, "gear-extra");
        // One with something in the background is asked about first: its program is begun anew for it.
        h.app.model.chats.get_mut("p").unwrap().members[0].bg_tasks = vec![json!({ "id": "1" })];
        h.app.sent.borrow_mut().clear();
        h.click(Role::Switch, "m");
        h.settle();
        assert!(h.app.sent.borrow().is_empty());
        h.click(Role::Button, "現在改");
        h.settle();
        assert_eq!(h.app.sent.borrow()[0]["t"], "ws_agent_settings");
        // A file is read over it all.
        h.app.model.apply(json!({ "t": "guide", "session": "s", "path": "CLAUDE.md", "text": "old" }));
        h.app.open_gear("p", Some(Spot::Extra(Some("a".into()), Kind::Guides)));
        h.settle();
        h.click(Role::Button, "預覽 CLAUDE.md");
        for _ in 0..20 {
            h.frame();
        }
        h.app.model.apply(json!({ "t": "guide", "session": "s", "path": "CLAUDE.md", "text": "用中文回答" }));
        h.settle();
        assert!(h.find(Role::Label, "用中文回答").is_some());
    }

    #[test]
    fn a_project_is_set_up_on_a_page_of_its_own() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.open_project("s".into());
        h.settle();
        picture(&mut h, "gear-project");
        assert!(h.find(Role::Label, "切換聊天時，未送出的文字要怎麼處理？").is_none());
        h.click(Role::Label, "MCP");
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Switch, "gh");
        h.settle();
        assert_eq!((&h.app.sent.borrow()[0]["t"], &h.app.sent.borrow()[0]["mcp"], &h.app.sent.borrow()[0]["prompt"]), (&json!("session_settings"), &json!(["gh", "m"]), &json!("Rust")));
        h.click(Role::Button, "返回");
        h.settle();
        h.click(Role::Button, "返回");
        h.settle();
        assert!(h.app.set.project.is_none() && h.find(Role::Label, "切換聊天時，未送出的文字要怎麼處理？").is_some());
    }

    #[test]
    fn a_new_chat_opens_its_settings_and_nothing_is_sent_without_an_agent() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.open("p");
        h.app.model.roster.insert("p".into(), h.app.model.chats["p"].members.clone());
        h.app.acts.push(Act::Create("s".into(), "workspace", None));
        h.settle();
        h.app.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" }, "n": { "kind": "workspace", "title": "新的" } },
            "closed": [{ "id": "k", "kind": "agents", "panel": "n", "chat_name": "新的", "members": [{ "alias": "claude", "kind": "claude" }] }],
            "sessions": [{ "id": "s", "name": "Recursion", "cwd": "/src/recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }, { "id": "w2", "root": { "panel": "n" } }] }] } }));
        h.app.follow();
        h.app.model.apply(json!({ "t": "ws_state", "panel": "n", "ws": { "messages": [], "members": [] } }));
        h.settle();
        assert_eq!((h.app.open.as_deref(), h.app.materials), (Some("n"), Some(Tab::Set)));
        // None joins by itself; those of the one before are there for a click.
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "ws_like"));
        h.click(Role::Label, "用上次那組");
        h.settle();
        assert!(h.app.sent.borrow().contains(&json!({ "t": "ws_like", "panel": "n", "from": "p" })));
        assert!(h.find(Role::Label, "要先加入 agent 才能聊天。").is_some());
        picture(&mut h, "gear-new");
        h.app.materials = None;
        h.settle();
        h.app.mention.focus = true;
        h.settle();
        h.type_text("嗨");
        h.app.sent.borrow_mut().clear();
        h.key(Key::Enter);
        h.settle();
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "ws_send"));
        assert_eq!((h.app.drafts["n"].text.as_str(), h.app.materials), ("嗨", Some(Tab::Set)), "the words stay, and there is where to add one");
        let joined = json!({ "id": "j", "seq": 1, "ts": 1, "from": "m", "kind": "system", "text": "@claude 加入了群聊" });
        h.app.model.apply(json!({ "t": "ws_member", "panel": "n", "member": { "id": "m", "alias": "claude", "kind": "claude", "status": "idle" } }));
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "n", "msg": joined }));
        h.settle();
        assert!(h.find(Role::Label, "直接打字送出就會開始。").is_some());
        picture(&mut h, "gear-ready");
        h.app.mention.focus = true;
        h.settle();
        h.key(Key::Enter);
        h.settle();
        assert!(h.app.sent.borrow().iter().any(|m| m["t"] == "ws_send" && m["text"] == "嗨"));
        assert_eq!(h.app.materials, None, "set up and begun");
        // All its agents gone: said, and nothing goes out.
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "n", "msg": { "id": "x", "seq": 2, "ts": 2, "from": "you", "kind": "text", "text": "嗨" } }));
        h.app.model.apply(json!({ "t": "ws_member_removed", "panel": "n", "member": "m" }));
        h.settle();
        assert!(h.find(Role::Label, "現在沒有 agent，要加入 agent 才能送出。").is_some());
        h.app.open_gear("n", None);
        h.settle();
        picture(&mut h, "gear-none");
        h.click(Role::Button, "最近移出的 1 個");
        h.settle();
        h.app.sent.borrow_mut().clear();
        h.click(Role::Button, "放回來");
        h.settle();
        assert_eq!(*h.app.sent.borrow(), [json!({ "t": "closed_reopen", "id": "k" })]);
    }

    #[test]
    fn a_login_has_a_terminal_over_the_settings() {
        let mut h = sample();
        with_settings(&mut h);
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.app.page("帳號");
        h.app.model.apply(json!({ "t": "setup_panel", "panel": "setup-login-y", "title": "登入 Codex" }));
        h.settle();
        assert!(h.app.terms.contains_key("setup-login-y"));
        assert!(h.app.sent.borrow().iter().any(|m| m["t"] == "term_attach" && m["panel"] == "setup-login-y"));
        h.key(Key::Escape);
        h.settle();
        assert!(h.app.setup.is_some(), "Escape is the program's");
        h.click(Role::Button, "關閉");
        h.settle();
        assert!(h.app.setup.is_none() && h.app.terms.is_empty());
        assert!(h.app.sent.borrow().contains(&json!({ "t": "setup_close", "panel": "setup-login-y" })));
        assert!(h.find(Role::Label, "軟體資訊").is_some(), "the settings are still there");
    }

    #[test]
    fn a_chat_is_named_and_an_agent_set_beside_it() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.model.apply(json!({ "t": "ws_settings", "panel": "p", "settings": { "name": "dev", "rules": "r", "mcp": { "m": true } } }));
        h.app.open_gear("p", None);
        h.settle();
        h.app.sent.borrow_mut().clear();
        let field = h.all(Role::TextInput).into_iter().find(|f| f.node.value().is_some_and(|v| v == "dev")).expect("the name");
        let (x, y) = field.center();
        h.click_at((x, y));
        h.shortcut(Shortcut::command('a'));
        h.type_text("新名字");
        h.settle();
        assert!(h.app.sent.borrow().is_empty(), "not while it is written");
        h.key(Key::Enter);
        h.settle();
        assert_eq!(*h.app.sent.borrow(), [json!({ "t": "ws_settings", "panel": "p", "settings": { "name": "新名字", "rules": "r", "mcp": { "m": true } } })]);
        // Left while something is written in it: that is kept too, and once.
        h.app.sent.borrow_mut().clear();
        h.app.model.apply(json!({ "t": "ws_settings", "panel": "p", "settings": { "name": "新名字", "rules": "r" } }));
        h.shortcut(Shortcut::command('a'));
        h.type_text("再一個");
        h.app.materials = None;
        h.settle();
        assert_eq!(h.app.sent.borrow().len(), 1);
        assert_eq!(h.app.sent.borrow()[0]["settings"]["name"], "再一個");
        // What is done to an agent most is in its line, and leaves its page closed.
        h.app.sent.borrow_mut().clear();
        h.app.open_gear("p", None);
        h.settle();
        picture(&mut h, "gear-line");
        let (x, y) = h.all(Role::Button).into_iter().find(|b| b.node.label().is_some_and(|n| n == "靜音")).expect("its button").center();
        h.click_at((x, y));
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_mute", "panel": "p", "member": "a", "on": true }));
        assert!(h.app.mat.set.path.is_empty(), "its page stays closed");
        h.app.sent.borrow_mut().clear();
        h.app.open_gear("p", Some(Spot::Agent("a".into())));
        h.settle();
        picture(&mut h, "gear-agent");
        h.click(Role::Button, "靜音");
        h.settle();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "ws_mute", "panel": "p", "member": "a", "on": true }));
    }

    #[test]
    fn a_change_does_not_take_back_the_one_just_before_it() {
        let mut h = sample();
        with_settings(&mut h);
        let set = |h: &mut Harness<Window>, patch: Value| {
            let m = h.app.model.chats["p"].members[0].clone();
            h.app.acts.push(Act::Send(crate::settings::agent("p", &m, patch)));
            h.settle();
            sent(h, "ws_agent_settings").pop().unwrap()
        };
        // The daemon hasn't said the first yet.
        set(&mut h, json!({ "prompt": "只寫測試", "skills": { "a": true } }));
        let now = set(&mut h, json!({ "mode": "plan" }));
        assert_eq!((&now["prompt"], &now["mode"], now.get("own")), (&json!("只寫測試"), &json!("plan"), None));
        let now = set(&mut h, json!({ "skills": { "b": true } }));
        assert_eq!((&now["skills"], &now["mode"]), (&json!({ "a": true, "b": true }), &json!("plan")));
        // Said by the daemon, and then another turned on elsewhere: that one stays too.
        let all = |h: &mut Harness<Window>, v: Value| {
            let mut m = serde_json::json!({ "id": "a", "alias": "claude", "kind": "claude", "status": "idle", "mode": "plan", "prompt": "只寫測試" });
            m["skills"] = v;
            h.app.got(json!({ "t": "ws_member", "panel": "p", "member": m }));
        };
        all(&mut h, json!({ "a": true, "b": true }));
        all(&mut h, json!({ "a": true, "b": true, "c": true }));
        let now = set(&mut h, json!({ "skills": { "a": true, "b": true, "c": true, "d": true } }));
        assert_eq!(now["skills"], json!({ "a": true, "b": true, "c": true, "d": true }));
        set(&mut h, json!({ "prompt": "壞的" }));
        // Refused, it isn't sent again with the next.
        h.app.model.apply(json!({ "t": "error", "msg": "no" }));
        assert!(h.app.told_off().is_some());
        let now = set(&mut h, json!({ "effort": "low" }));
        assert_eq!((&now["prompt"], &now["effort"]), (&json!("只寫測試"), &json!("low")));
    }

    #[test]
    fn what_an_agent_left_running_is_asked_about_when_it_is_busy_too() {
        let mut h = sample();
        with_settings(&mut h);
        let m = &mut h.app.model.chats.get_mut("p").unwrap().members[0];
        m.status = "thinking".into();
        m.bg_tasks = serde_json::from_value(json!([{ "id": "t", "description": "測試" }])).unwrap();
        let m = m.clone();
        h.app.save_agent("p", &m, json!({ "mode": "plan" }));
        h.settle();
        assert!(sent(&h, "ws_agent_settings").is_empty());
        h.click(Role::Button, "現在改");
        h.settle();
        let now = sent(&h, "ws_agent_settings").pop().unwrap();
        assert!(now["mode"] == "plan" && now.get("own").is_none());
    }

    #[test]
    fn a_projects_settings_open_over_a_page_and_a_chats_ask_for_its_own_project() {
        let mut h = sample();
        with_settings(&mut h);
        h.app.open(crate::home::DASHBOARD);
        h.frame();
        h.app.acts.push(Act::ProjectSettings("s".into()));
        h.settle();
        assert!(shows(&h, "專案設定"));
        h.app.open("p");
        h.settle();
        h.app.open_gear("p", None);
        h.settle();
        h.app.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" }, "q": { "kind": "workspace", "title": "別的" } },
            "sessions": [{ "id": "s", "name": "Recursion", "cwd": "/a", "windows": [{ "id": "w", "root": { "panel": "p" } }] }, { "id": "s2", "name": "另一個", "cwd": "/b", "windows": [{ "id": "w2", "root": { "panel": "q" } }] }] } }));
        h.settle();
        // It hasn't come yet: something turns.
        h.app.open("q");
        h.frame();
        assert_eq!(sent(&h, "guides_list").pop().unwrap()["session"], "s2");
    }

    #[test]
    fn the_settings_open_by_their_key_and_keep_what_they_do_not_know() {
        let mut h = sample();
        with_settings(&mut h);
        h.shortcut(Shortcut::command(','));
        h.settle();
        assert!(h.find(Role::Label, "配色").is_some());
        assert_eq!(h.app.prefs.theme, "claude-dark", "as the daemon has it");
        h.app.sent.borrow_mut().clear();
        h.app.page("Agents");
        h.settle();
        h.click(Role::Switch, "reasoning summary");
        h.click(Role::Switch, "thinking");
        h.app.page("咒語");
        h.settle();
        assert!(h.find(Role::Label, "/Debate").is_none());
        h.click(Role::Switch, "在選單顯示 /Doc");
        h.settle();
        let sent = h.app.sent.borrow().clone();
        assert_eq!(sent[0], json!({ "t": "set_tools_off", "off": [] }));
        assert_eq!(sent[1]["off"], json!(["codex.reasoning", "claude.thinking"]));
        assert_eq!(sent[2]["spells"][0], json!({ "id": "doc", "name": "Doc", "prompt": "Write this as a document", "later": true, "hidden": true }));
        assert_eq!(sent[2]["spells"].as_array().unwrap().len(), 3);
        h.key(Key::Escape);
        h.settle();
        assert!(h.find(Role::Label, "軟體資訊").is_none());
    }

    #[test]
    fn the_language_the_fonts_and_the_terminals_are_set_at_once() {
        let mut h = sample();
        with_settings(&mut h);
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.click(Role::ComboBox, "語言");
        h.settle();
        h.click(Role::ListBoxOption, "English");
        h.settle();
        assert!(h.app.sent.borrow().contains(&json!({ "t": "set_lang", "lang": "en" })));
        assert!(h.find(Role::Label, "Interface font").is_some() && h.find(Role::Label, "介面字型").is_none());
        // The daemon's word on it, as another window gets it.
        h.app.model.lang = Some("zh-TW".into());
        h.settle();
        assert!(h.find(Role::Label, "介面字型").is_some());
        h.click(Role::RadioButton, "一律深色");
        h.settle();
        assert!(h.app.prefs.term_dark);
        h.scroll_at((700.0, 500.0), 0.0, 2000.0);
        h.settle();
        let up = h.all(Role::Button).into_iter().rfind(|b| b.name() == Some("＋")).unwrap().center();
        h.click_at(up);
        h.settle();
        assert_eq!(h.app.prefs.term_px, 14);
        h.app.prefs.mono = "No Such Font".into();
        h.settle();
        assert!(h.find(Role::Label, "這台電腦沒有這個字型，先用預設的。").is_some());
        picture(&mut h, "app-general-end");
    }

    /// Every page in English, with nothing of its own in Chinese left: what is Chinese is said by someone.
    /// `CPUI_UPDATE_SNAPSHOTS=1` leaves its pictures.
    #[test]
    fn it_speaks_english() {
        fn chinese(s: &str) -> bool {
            s.chars().any(|c| ('\u{2e80}'..='\u{9fff}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c) && c != '＋' && c != '＊')
        }
        let mut h = Harness::with(Setup::new().size(1280, 820).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), window(vec![]).app);
        let t = |id: &str, seq: u64, from: &str, text: &str| json!({ "id": id, "seq": seq, "ts": 1_766_000_000_000u64, "from": from, "kind": "text", "text": text, "turn": true });
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": {
            "messages": [t("1", 1, "you", "How should the chat be laid out?"), t("2", 2, "a", "Keep what people know. Projects on the left, the chat in the middle.")],
            "members": [{ "id": "a", "alias": "claude", "kind": "claude", "status": "idle", "model": "opus" }, { "id": "b", "alias": "codex", "kind": "codex", "status": "idle", "model": "gpt" }],
            "artifacts": [{ "id": "x", "kind": "doc", "target": "d", "title": "The chat window", "by": "b", "updated": 1 }],
            "threads": [{ "id": "th", "num": 1, "quote": "Keep what people know", "agent": "a", "status": "idle", "messages": [] }],
            "todo_lists": [{ "id": "l", "num": 1, "name": "To check", "items": [{ "id": "i", "num": 1, "text": "The layout", "state": "done" }] }],
            "polls": [{ "id": "q", "num": 1, "question": "Which first?", "options": ["Chat", "Materials"], "voters": ["a", "b"], "votes": [], "status": "open" }]
        } }));
        with_settings(&mut h);
        h.app.model.apply(json!({ "t": "state", "state": { "lang": "en", "theme": "claude-dark", "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "cwd": "/src/recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        let mut left = std::collections::BTreeSet::new();
        // What the samples say themselves.
        let theirs = ["比較一下", "請審查我", "請複看", "範圍", "驗證", "筆記", "個人", "把設定頁", "舊的聊天", "最強", "預設模型", "工作", "看一個", "畫圖表", "畫架構圖", "程式結束了", "繁體中文", "中文 0Oo"];
        let mut see = |h: &mut Harness<Window>, name: &str| {
            h.app.model.lang = Some("en".into());
            if h.app.open.as_deref() == Some(crate::home::DASHBOARD) || name == "settings-storage" {
                h.advance(Duration::from_millis(200));
                with_reports(h);
            }
            h.settle();
            for role in [Role::Label, Role::Button, Role::TextInput, Role::Switch, Role::MenuItem, Role::RadioButton, Role::Tab, Role::ComboBox, Role::Heading] {
                left.extend(h.all(role).iter().filter_map(|e| e.name()).filter(|n| chinese(n) && !theirs.iter().any(|t| n.contains(t))).map(|n| format!("{name}: {n}")));
            }
            picture(h, &format!("en-{name}"));
        };
        see(&mut h, "chat");
        for (tab, name) in [(Tab::All, "materials"), (Tab::Threads, "threads"), (Tab::Tasks, "tasks"), (Tab::Polls, "polls"), (Tab::Know, "knowledge-tab"), (Tab::Find, "find-tab")] {
            h.app.materials = Some(tab);
            see(&mut h, name);
        }
        h.app.materials = None;
        for (to, name) in [(None, "set-chat"), (Some(Spot::Agent("a".into())), "set-agents"), (Some(Spot::Extra(Some("a".into()), crate::extras::Kind::Skills)), "set-extras"), (Some(Spot::Add), "set-join"), (Some(Spot::Gone), "set-gone")] {
            h.app.open_gear("p", to);
            see(&mut h, name);
        }
        h.app.open_project("s".into());
        see(&mut h, "set-project");
        h.app.set.project = None;
        h.app.materials = None;
        with_reports(&mut h);
        h.app.model.apply(with_home());
        for (page, name) in [(WELCOME, "welcome"), (crate::home::KNOWLEDGE, "knowledge"), (crate::home::DASHBOARD, "usage")] {
            h.app.open(page);
            see(&mut h, name);
        }
        for tab in ["team", "tools", "errors"] {
            h.app.prefs.dash.tab = tab.into();
            see(&mut h, tab);
        }
        h.app.open("p");
        h.shortcut(Shortcut::command(','));
        for p in ["General", "Agents", "Accounts", "Extensions", "Spells", "Remote hosts", "Storage", "Shortcuts", "About"] {
            h.app.page(p);
            see(&mut h, &format!("settings-{}", p.to_lowercase().replace(' ', "-")));
        }
        assert!(left.is_empty(), "{left:#?}");
    }

    pub fn sample() -> Harness<Window> {
        let codex = "草稿跟著聊天走。從 dev 切到 release，再回來時，文字和引用都應該還在。\n\n| 操作 | 回來時看到 |\n|---|---|\n| 切換聊天 | 原本的草稿與引用 |\n| 閱讀舊訊息 | 停在原來的位置 |\n| 回到最新 | 繼續跟著新訊息捲動 |";
        let t = |id: &str, seq: u64, from: &str, text: &str| json!({ "id": id, "seq": seq, "ts": 1_766_000_000_000u64, "from": from, "kind": "text", "text": text, "turn": true });
        let messages = json!([
            t("1", 1, "you", "聊天視窗先怎麼排？"),
            t("2", 2, "a", "先保留大家熟悉的位置。左邊切換專案，中間看對話，右邊按需要打開素材。\n\n**同一個聊天**裡，兩位 agent 各自保留上下文。"),
            t("3", 3, "you", "切換聊天時，未送出的文字要怎麼處理？"),
            t("4", 4, "b", codex),
            t("5", 5, "a", "我會再測一次中文輸入。選字時按 Enter 只確認候選字，選完後再按才送出。"),
        ]);
        let mut h = Harness::with(Setup::new().size(1280, 820).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), window(vec![]).app);
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": {
            "messages": messages,
            "members": [{ "id": "a", "alias": "claude", "kind": "claude", "status": "idle", "model": "opus" }, { "id": "b", "alias": "codex", "kind": "codex", "status": "idle", "model": "gpt" }],
            "artifacts": [{ "id": "x", "kind": "doc", "target": "d", "title": "聊天視窗設計規格", "by": "b", "updated": 1 }],
            "threads": [{ "id": "th", "num": 1, "quote": "兩位 agent 各自保留上下文", "agent": "a", "status": "idle", "messages": [] }],
            "todo_lists": [{ "id": "l", "num": 1, "name": "CPUI 介面驗收", "items": [{ "id": "i", "num": 1, "text": "核對聊天版面", "state": "done" }, { "id": "j", "num": 2, "text": "測試跨段選字", "state": "doing" }, { "id": "k", "num": 3, "text": "驗證注音輸入", "state": "todo" }] }],
            "polls": [{ "id": "q", "num": 1, "question": "先做哪個？", "options": ["聊天", "素材"], "voters": ["a", "b"], "votes": [], "status": "open" }]
        } }));
        h
    }

    #[test]
    fn changes_no_longer_kept_say_so_instead_of_being_waited_for() {
        let mut h = sample();
        h.app.acts.push(Act::Changes { panel: "p".into(), id: "k9".into() });
        h.frame();
        h.frame();
        assert!(!shows(&h, "這次改動的紀錄已經不在了"));
        h.app.got(json!({ "t": "error", "msg": "這次改動的紀錄已經不在了" }));
        h.settle();
        assert!(shows(&h, "這次改動的紀錄已經不在了"));
        h.click(Role::Button, "關閉");
        h.settle();
        assert!(h.app.changes.is_none());
    }

    #[test]
    fn what_a_turn_changed_is_a_line_under_it_that_opens_the_files() {
        let mut h = sample();
        let before: String = (1..=60).map(|i| format!("    let n{i} = {i};\n")).collect();
        let after = before.replace("n30 = 30", "n30 = 31").replace("    let n31 = 31;\n", "") + "    done();\n";
        let ws = json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "c", "seq": 6, "ts": 1_766_000_000_500u64, "from": "a", "kind": "changes", "changes": "k1",
            "changed": [{ "path": "crates/recursion-cpui/src/chat.rs", "add": 2, "del": 2 }, { "path": "README.md", "add": 1, "del": 0, "new": true }] } });
        h.app.model.apply(ws);
        h.frame();
        h.assert_snapshot("changes-row");
        assert!(h.app.lines["p"].1.iter().any(|r| matches!(r, Row::Changed(_))));
        let at = h.find(Role::Label, "改了 2 個檔案").unwrap().rect();
        h.click_at((at.x + 5.0, at.y + 5.0));
        h.frame();
        assert_eq!(h.app.sent.borrow().last().unwrap(), &json!({ "t": "changes_read", "panel": "p", "id": "k1" }));
        h.app.model.apply(json!({ "t": "changes", "panel": "p", "id": "k1", "files": [
            { "path": "crates/recursion-cpui/src/chat.rs", "before": before, "after": after }, { "path": "README.md", "before": "", "after": "# Hi\n" }] }));
        h.frame();
        h.frame();
        h.assert_snapshot("changes");
        // From change to change, and on into the next file; back to the last of the one before.
        let at = |h: &Harness<Window>| { let c = h.app.changes.as_ref().unwrap(); (c.file, c.at) };
        h.click(Role::Button, "下一個變更");
        h.frame();
        assert_eq!(at(&h), (0, 1));
        h.click(Role::Button, "下一個變更");
        h.frame();
        assert_eq!(at(&h), (1, 0));
        h.click(Role::Button, "上一個變更");
        h.frame();
        h.frame();
        assert_eq!(at(&h), (0, 1));
        h.click(Role::RadioButton, "合併");
        h.frame();
        h.frame();
        assert!(h.app.prefs.diff_one);
        h.assert_snapshot("changes-one");
        h.click(Role::Button, "關閉");
        h.frame();
        h.frame();
        assert!(h.app.changes.is_none());
    }

    /// The Tasks page over three projects: two agents at work in the first, one in the second.
    fn with_tasks(size: (u32, u32)) -> Harness<Window> {
        let mut h = sample();
        h.resize(size.0, size.1);
        let panel = |t: &str| json!({ "kind": "workspace", "title": t });
        let project = |id: &str, name: &str, p: &str| json!({ "id": id, "name": name, "windows": [{ "id": format!("w{id}"), "root": { "panel": p } }] });
        h.app.model.apply(json!({ "t": "state", "state": { "theme": "claude-dark", "panels": { "p": panel("dev"), "q": panel("首頁"), "r": panel("筆記") }, "sessions": [project("s", "Recursion", "p"), project("t", "網站改版", "q"), project("u", "讀書", "r")] } }));
        let now = crate::look::now();
        let day = 86_400_000;
        let done = |i: u64, text: &str| json!({ "msg": format!("m{i}"), "text": text, "done": if i == 0 { 2 } else { 4 }, "of": 4, "from": if i % 2 == 0 { "a" } else { "b" }, "at": now - i * day / 2, "took": 36_000 });
        let names = json!({ "a": { "alias": "claude", "kind": "claude" }, "b": { "alias": "codex", "kind": "codex" } });
        let many: Vec<Value> = (0..40).map(|i| done(i * 20, &format!("第 {i} 件"))).collect();
        h.app.model.apply(json!({ "t": "tasks", "mark": "1", "chats": [
            { "panel": "p", "names": names, "done": many, "runs": [
                { "from": "a", "n": 0, "status": "thinking", "since": now - 185_000, "msg": "l", "step": 1, "title": "任務頁重做", "text": "寫任務頁", "done": 1, "of": 3 },
                { "n": 1, "from": "b", "status": "thinking", "since": now - 61_000, "msg": "", "asked": "↩#12\n> 引用的\n看一下 分頁列" }] },
            { "panel": "q", "names": names, "done": [done(1, "換大圖")], "runs": [{ "from": "a", "status": "waiting_permission", "since": now - 5_000, "msg": "x", "step": 0, "text": "刪掉舊圖", "done": 0, "of": 2 }], "rest": [{ "n": 1, "from": "b", "status": "idle", "text": "換大圖", "at": now - 7_200_000, "msg": "z" }] },
            { "panel": "r", "names": names, "done": [done(6, "整理第三章")], "runs": [], "rest": [{ "n": 0, "from": "a", "status": "idle", "text": "整理第三章", "at": now - 3 * day, "msg": "y" }, { "n": 1, "from": "b", "status": "idle", "at": 0, "msg": "" }] }] }));
        h.app.open(crate::home::TASKS);
        h.settle();
        h
    }

    /// Whether these words are anywhere, once or more.
    fn seen(h: &Harness<Window>, words: &str) -> bool {
        h.all(Role::Label).iter().any(|x| x.name() == Some(words))
    }

    /// The one of this name in the page's list, not in the sidebar: the first of them.
    fn on_page(h: &Harness<Window>, name: &str) -> cpui::Rect {
        let end = h.get(Role::Splitter, "清單的寬度").rect().x;
        h.all(Role::Label).iter().filter(|x| x.name() == Some(name)).map(|x| x.rect()).filter(|r| r.x > 290.0 && r.x < end).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or_else(|| panic!("{name}"))
    }

    fn press(h: &mut Harness<Window>, name: &str) {
        let at = on_page(h, name);
        h.click_at((at.x + 4.0, at.y + 4.0));
        h.settle();
    }

    #[test]
    fn subagents_sent_out_together_are_of_the_step_they_worked_through_longest() {
        let todos: Vec<crate::model::Step> = serde_json::from_value(json!([{ "id": 1, "text": "一", "state": "done", "spans": [[1_000, 12_000]] }, { "id": 2, "text": "二", "state": "done", "spans": [[12_000, 80_000]] }])).unwrap();
        let of = |all: Value| {
            let all: Vec<crate::model::Msg> = serde_json::from_value(all).unwrap();
            let calls: Vec<_> = all.iter().collect();
            all.iter().map(|m| crate::plan::step_of(&todos, &calls, m).unwrap()).collect::<Vec<_>>()
        };
        let sub = |id: &str, ts: u64, ended: Option<u64>| json!({ "id": id, "ts": ts, "ended": ts + 100, "result": "Async agent launched", "sub": { "done": ended.is_some(), "ended": ended } });
        // Sent out before the first was ticked: one was over by then, and goes with the others.
        assert_eq!(of(json!([{ "id": "t", "ts": 2_000, "ended": 70_000 }, sub("a", 3_000, Some(11_000)), sub("b", 5_000, Some(27_000)), sub("c", 7_000, None)])), [0, 1, 1, 1]);
        // One alone, over within its step; another after a tool is on its own.
        assert_eq!(of(json!([sub("a", 2_000, Some(11_000)), { "id": "t", "ts": 4_000 }, sub("b", 9_000, Some(40_000))])), [0, 0, 1]);
        // One waited for ends with its call.
        assert_eq!(of(json!([{ "id": "a", "ts": 2_000, "ended": 11_000, "result": "好了", "sub": { "done": true } }])), [0]);
    }

    #[test]
    fn the_tasks_page_tells_how_many_subagents_a_step_took() {
        let mut h = with_tasks((1280, 1000));
        let t0 = crate::look::now() - 180_000;
        let sub = |id: &str, name: &str, s: u64| json!({ "id": id, "from": "a", "kind": "tool", "name": "Agent", "ts": t0 + 9_000, "ended": t0 + 9_050, "summary": name, "detail": name, "result": "Async agent launched", "sub": { "done": true, "ended": t0 + 9_000 + s * 1000, "tools": 2, "report": "沒有問題" } });
        h.app.model.apply(json!({ "t": "task_turn", "mark": "1", "panel": "p", "from": "a", "msg": "l", "asked": { "text": "測一下新版" }, "messages": [
            { "id": "l", "from": "a", "kind": "todo", "ts": t0, "turn": true, "todos": [
                { "id": 1, "text": "確認版本和背景程式", "state": "done", "spans": [[t0, t0 + 11_000]] },
                { "id": 2, "text": "三個 subagent 分頭檢查", "state": "doing", "spans": [[t0 + 11_000, 0]] }] },
            { "id": "t", "from": "a", "kind": "tool", "name": "Bash", "ts": t0 + 1_000, "ended": t0 + 3_000, "summary": "cat log", "detail": "cat log", "result": "" },
            sub("s1", "檢查更新後的錯誤紀錄", 1), sub("s2", "找介面裡殘留的藍色", 20), sub("s3", "檢查任務頁的核准按鈕", 41)] }));
        h.settle();
        picture(&mut h, "tasks-subs");
        for there in ["1 個工具", "3 個 subagent", "檢查任務頁的核准按鈕", "41 秒"] {
            assert!(seen(&h, there), "{there}");
        }
    }

    #[test]
    fn what_waits_for_a_yes_is_told_with_its_command() {
        let mut h = with_tasks((1280, 1000));
        h.click(Role::Label, "等你核准：刪掉舊圖");
        h.settle();
        h.app.model.apply(json!({ "t": "task_turn", "mark": "1", "panel": "q", "from": "a", "msg": "x", "asked": { "text": "清一清舊圖" }, "messages": [
            { "id": "x", "from": "a", "kind": "todo", "ts": 1, "turn": true, "todos": [{ "id": 1, "text": "刪掉舊圖", "state": "doing", "spans": [[1, 0]] }, { "id": 2, "text": "看有沒有破圖", "state": "todo", "spans": [] }] },
            { "id": "ask", "from": "a", "kind": "permission", "ts": 2, "tool": "Bash", "summary": "rm old.png", "detail": "rm design/old.png", "request_id": "r1", "state": "pending" }] }));
        h.settle();
        picture(&mut h, "tasks-waits");
        assert!(seen(&h, "rm design/old.png") && seen(&h, "步驟 0 / 2"));
        // Answered here, once.
        h.click(Role::Button, "允許");
        h.settle();
        assert_eq!(sent(&h, "ws_perm"), [json!({ "t": "ws_perm", "request_id": "r1", "decision": "allow" })]);
        assert!(!seen(&h, "rm design/old.png") && h.app.open.as_deref() != Some("q"));
    }

    #[test]
    fn the_tasks_page_shows_who_is_on_what_and_all_it_did() {
        let mut h = with_tasks((1280, 1000));
        assert!(!h.app.sent.borrow().iter().all(|m| m["t"] != "tasks"));
        for there in ["任務頁重做", "看一下 分頁列", "@claude · 1 / 3 · 寫任務頁", "等你核准：刪掉舊圖", "3 天前", "歷史 40", "閒置 1"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(!seen(&h, "2 位在跑") && !seen(&h, "第 0 件"), "told by what is under it");
        assert!(!seen(&h, "換大圖") && !seen(&h, "整理第三章") && !seen(&h, "閒置 2"), "at rest: folded, and a project of only such");
        // By their names, whoever is at work.
        let y = |name: &str| h.all(Role::Label).iter().filter(|x| x.name() == Some(name)).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap().y;
        assert!(y("Recursion") < y("網站改版") && y("網站改版") < y("讀書"));
        // One at rest: what it did last, asked for by its message.
        press(&mut h, "讀書");
        assert!(!seen(&h, "還沒執行過"));
        press(&mut h, "閒置 2");
        h.click(Role::Label, "還沒執行過");
        h.settle();
        assert!(!seen(&h, "載入中…"));
        h.click(Role::Label, "3 天前");
        h.settle();
        assert_eq!(sent(&h, "task_turn").pop().unwrap()["msg"], "y");
        assert!(seen(&h, "@claude · 讀書 › 筆記 · 最後執行：3 天前"));
        // Folded again, the one looked at stays in sight; the other projects' stay as they are.
        press(&mut h, "閒置 2");
        assert!(seen(&h, "閒置 1") && !seen(&h, "還沒執行過") && seen(&h, "3 天前") && !seen(&h, "2 小時前"));
        let mut h = with_tasks((1280, 1000));
        // The first at work is looked at at once; it is asked for by its turn.
        let ask = sent(&h, "task_turn").pop().unwrap();
        assert_eq!((&ask["panel"], &ask["from"], &ask["msg"]), (&json!("p"), &json!("a"), &json!("l")));
        h.click(Role::Label, "@claude · 1 / 3 · 寫任務頁");
        h.settle();
        let ask = sent(&h, "task_turn").pop().unwrap();
        assert_eq!((&ask["from"], &ask["msg"]), (&json!("a"), &json!("l")));
        let t0 = crate::look::now() - 180_000;
        let step = |id: u32, text: &str, state: &str, spans: Value| json!({ "id": id, "text": text, "state": state, "spans": spans });
        let tool = |id: &str, at: u64, sum: &str, result: &str| json!({ "id": id, "from": "a", "kind": "tool", "name": "Bash", "ts": t0 + at, "ended": t0 + at + 900, "summary": sum, "detail": sum, "result": result });
        let turn = json!({ "t": "task_turn", "mark": "1", "panel": "p", "from": "a", "msg": "l", "asked": { "text": "> ↩#3\n> 舊的\n做任務頁" }, "messages": [
            { "id": "l", "from": "a", "kind": "todo", "ts": t0, "turn": true, "todos": [step(1, "看舊版", "done", json!([[t0 + 2_000, t0 + 60_000]])), step(2, "寫任務頁", "doing", json!([[t0 + 60_000, 0]])), step(3, "測試", "todo", json!([]))] },
            tool("t0", 500, "ls 之前", "a"),
            tool("t1", 3_000, "cat 舊版.rs", "舊版的內容"),
            { "id": "w", "from": "a", "kind": "text", "ts": t0 + 61_000, "text": "先做**左邊**。" },
            tool("t2", 62_000, "cargo check", "沒有錯"),
        ] });
        h.app.model.apply(turn);
        h.settle();
        picture(&mut h, "tasks");
        for there in ["任務頁重做", "你交代的", "做任務頁", "步驟 1 / 3", "看舊版", "測試", "先做左邊。", "cargo check"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(!seen(&h, "cat 舊版.rs") && !seen(&h, "沒有錯") && !seen(&h, "ls 之前"), "another step's, and what is unfolded by a click");
        h.click(Role::Label, "cargo check");
        h.settle();
        assert!(seen(&h, "沒有錯"));
        h.click(Role::Label, "看舊版");
        h.settle();
        assert!(seen(&h, "cat 舊版.rs"));
        assert!(!h.output().repaint, "nothing moves of itself");
        // What was done stands at the right; one of it, then down to the next by the key, and back.
        press(&mut h, "歷史 40");
        picture(&mut h, "tasks-past");
        for there in ["Recursion · 做完 40 件", "@claude · 2 / 4", "@claude · 4 步"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(seen(&h, "任務頁重做") && !seen(&h, "你交代的"));
        h.click(Role::Label, "第 0 件");
        h.settle();
        assert_eq!(sent(&h, "task_turn").pop().unwrap()["msg"], "m0");
        h.key(Key::Down);
        h.settle();
        assert_eq!(sent(&h, "task_turn").pop().unwrap()["msg"], "m20");
        assert!(seen(&h, "這輪做了什麼") || seen(&h, "載入中…"));
        h.app.model.apply(json!({ "t": "task_turn", "mark": "2", "panel": "p", "from": "a", "msg": "m20", "asked": { "text": "舊的事" }, "messages": [] }));
        h.settle();
        assert!(seen(&h, "舊的事") && seen(&h, "沒有留下明細"));
        h.click(Role::Button, "回到歷史");
        h.settle();
        assert!(seen(&h, "Recursion · 做完 40 件") && !seen(&h, "舊的事"));
        h.click(Role::Label, "任務頁重做");
        h.settle();
        assert!(seen(&h, "你交代的") && !seen(&h, "第 0 件"));
        h.click(Role::Label, "到聊天看");
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("p"));
    }

    #[test]
    fn tasks_are_of_one_project_or_by_agent_and_fold() {
        let mut h = with_tasks((1280, 820));
        h.click(Role::Label, "Agent 3");
        h.settle();
        assert!(seen(&h, "@claude · Recursion › dev · 1 / 3 · 寫任務頁") && !seen(&h, "第 0 件"));
        picture(&mut h, "tasks-agents");
        // By how they stand, each group folded by its line.
        assert!(seen(&h, "還沒執行過") && seen(&h, "等你核准：刪掉舊圖"));
        let at = h.all(Role::Label).iter().filter(|x| x.name() == Some("閒置")).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((at.x + 4.0, at.y + 4.0));
        h.settle();
        assert!(!seen(&h, "還沒執行過") && seen(&h, "等你核准：刪掉舊圖"));
        // The sidebar has the same word.
        let at = h.all(Role::Label).iter().filter(|x| x.name() == Some("專案")).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((at.x + 4.0, at.y + 4.0));
        h.settle();
        // Folded, how many are at work is left; unfolded by the same line.
        press(&mut h, "Recursion");
        assert!(!seen(&h, "@claude · 1 / 3 · 寫任務頁") && seen(&h, "2 位在跑"));
        press(&mut h, "Recursion");
        assert!(seen(&h, "@claude · 1 / 3 · 寫任務頁"));
        let named = |h: &Harness<Window>| h.all(Role::Label).iter().filter(|x| x.name() == Some("Recursion")).map(|x| x.rect()).collect::<Vec<_>>();
        let before = named(&h);
        h.click(Role::Label, "所有專案");
        h.settle();
        // The list's own, not one it opened over.
        let at = named(&h).into_iter().find(|r| !before.contains(r)).unwrap();
        h.click_at((at.x + 4.0, at.y + 4.0));
        h.settle();
        picture(&mut h, "tasks-project");
        assert!(seen(&h, "所有聊天") && seen(&h, "任務頁重做") && !seen(&h, "刪掉舊圖"));
        press(&mut h, "歷史 40");
        assert!(seen(&h, "第 4 件"));
        // The day stays above what is of it.
        let y = h.find(Role::Label, "第 0 件").unwrap().rect().y;
        h.scroll_at((900.0, y + 60.0), 0.0, 700.0);
        h.settle();
        picture(&mut h, "tasks-scrolled");
        assert!(!seen(&h, "第 0 件"));
    }

    #[test]
    fn the_list_is_as_wide_as_the_line_beside_it_is_pulled() {
        let mut h = with_tasks((1280, 820));
        let x = |h: &Harness<Window>| h.get(Role::Splitter, "清單的寬度").rect().x + 2.5;
        let at = x(&h);
        h.drag_at((at, 400.0), (at + 80.0, 400.0));
        h.settle();
        assert!((478.0..=482.0).contains(&h.app.prefs.tasks), "{}", h.app.prefs.tasks);
        picture(&mut h, "tasks-wider");
        // The details keep their room, however far it is pulled.
        h.drag_at((at + 80.0, 400.0), (1270.0, 400.0));
        h.settle();
        assert!(x(&h) < 1280.0 - 410.0, "{}", x(&h));
    }

    #[test]
    fn a_projects_chats_stand_apart_if_they_are_more_than_one() {
        let mut h = with_tasks((1280, 1000));
        let now = crate::look::now();
        let panel = |t: &str| json!({ "kind": "workspace", "title": t });
        let own = |id: &str, p: &str| json!({ "id": id, "root": { "panel": p } });
        h.app.model.apply(json!({ "t": "state", "state": { "theme": "claude-dark", "panels": { "p": panel("dev"), "p2": panel("Chat 2"), "r": panel("筆記") }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [own("1", "p"), own("2", "p2")] }, { "id": "u", "name": "讀書", "windows": [own("3", "r")] }] } }));
        let names = json!({ "a": { "alias": "claude", "kind": "claude" }, "b": { "alias": "codex", "kind": "codex" } });
        let done = |id: &str, text: &str| json!({ "msg": id, "text": text, "done": 4, "of": 4, "from": "a", "at": now - 90_000_000, "took": 36_000 });
        h.app.model.apply(json!({ "t": "tasks", "mark": "2", "chats": [
            { "panel": "p", "names": names, "done": [done("m1", "拿掉藍色")], "runs": [{ "from": "a", "status": "thinking", "since": now - 125_000, "msg": "l", "step": 0, "title": "subagent 排對位置", "text": "排到同一項", "done": 0, "of": 4 }], "rest": [{ "n": 1, "from": "b", "status": "idle", "text": "驗證新版", "at": now - 7_200_000, "msg": "z" }] },
            { "panel": "p2", "names": names, "done": [], "runs": [{ "from": "a", "status": "thinking", "since": now - 61_000, "msg": "", "asked": "我要測試 執行一分鐘" }] },
            { "panel": "r", "names": names, "done": [done("m2", "整理第三章")], "rest": [{ "from": "a", "status": "idle", "text": "整理第三章", "at": now - 250_000_000, "msg": "y" }] }] }));
        h.settle();
        picture(&mut h, "tasks-chats");
        let at = |h: &Harness<Window>, name: &str| h.all(Role::Label).iter().filter(|x| x.name() == Some(name)).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        // Each under its own chat, without its name again.
        assert!(seen(&h, "@claude · 0 / 4 · 排到同一項") && seen(&h, "@claude"));
        assert!(at(&h, "dev").y < at(&h, "@claude · 0 / 4 · 排到同一項").y && on_page(&h, "驗證新版").y < at(&h, "Chat 2").y, "at rest since it was looked at: where it was");
        assert!(at(&h, "Chat 2").y < h.all(Role::Label).iter().filter(|x| x.name() == Some("我要測試 執行一分鐘")).map(|x| x.rect().y).fold(f32::MAX, f32::min));
        // A project of one chat doesn't tell it.
        assert!(at(&h, "筆記").x < 280.0);
        // Each its own history.
        press(&mut h, "歷史 1");
        assert!(seen(&h, "Recursion › dev · 做完 1 件") && seen(&h, "拿掉藍色") && !seen(&h, "整理第三章"));
        picture(&mut h, "tasks-chats-past");
        // Of one project too.
        let before: Vec<_> = h.all(Role::Label).iter().filter(|x| x.name() == Some("Recursion")).map(|x| x.rect()).collect();
        h.click(Role::Label, "所有專案");
        h.settle();
        let to = h.all(Role::Label).iter().filter(|x| x.name() == Some("Recursion")).map(|x| x.rect()).find(|r| !before.contains(r)).unwrap();
        h.click_at((to.x + 4.0, to.y + 4.0));
        h.settle();
        picture(&mut h, "tasks-chats-project");
        assert!(seen(&h, "所有聊天") && seen(&h, "我要測試 執行一分鐘") && !seen(&h, "整理第三章"));
    }

    #[test]
    fn a_project_is_open_while_something_runs_or_is_new_in_it() {
        let mut h = with_tasks((1280, 1000));
        let now = crate::look::now();
        let names = json!({ "a": { "alias": "claude", "kind": "claude" } });
        let one = |kind: &str, run: Value| { let mut c = json!({ "panel": "r", "names": names, "done": [], "runs": [], "rest": [] }); c[kind] = json!([run]); json!({ "t": "tasks", "mark": kind, "chats": [c] }) };
        let runs = one("runs", json!({ "from": "a", "status": "thinking", "since": now, "msg": "n", "title": "寫第四章" }));
        let rest = one("rest", json!({ "from": "a", "status": "idle", "text": "寫第四章", "at": now + 60_000, "msg": "n" }));
        let go = |h: &mut Harness<Window>, to: &str| { h.app.open(to); h.settle(); };
        assert!(!seen(&h, "寫第四章"));
        // Begun: open, and still once it is over, as nobody looked at it.
        h.app.model.apply(runs);
        h.app.tasks = Default::default();
        go(&mut h, "p");
        go(&mut h, crate::home::TASKS);
        assert!(seen(&h, "寫第四章"));
        go(&mut h, "p");
        h.app.model.apply(rest);
        go(&mut h, crate::home::TASKS);
        let new = |h: &Harness<Window>| h.all(Role::Label).iter().any(|x| x.name().is_some_and(|n| n.starts_with("未讀 · ")));
        assert!(seen(&h, "寫第四章") && new(&h));
        picture(&mut h, "tasks-new");
        // Folded by hand it says so.
        press(&mut h, "讀書");
        assert!(seen(&h, "1 件未讀") && !new(&h));
        press(&mut h, "讀書");
        // Looked at: no longer new, but where it was. The clock is before when it was over: so it is set.
        press(&mut h, "寫第四章");
        assert!(h.app.prefs.seen.contains_key("r/a"));
        h.app.prefs.seen.insert("r/a".into(), now + 90_000);
        h.settle();
        assert!(on_page(&h, "寫第四章").x > 290.0 && !new(&h));
        // Another picked, and the page opened anew: folded with the rest.
        h.app.tasks = Default::default();
        go(&mut h, "p");
        go(&mut h, crate::home::TASKS);
        assert!(!h.all(Role::Label).iter().any(|x| x.name() == Some("寫第四章") && x.rect().x < 700.0));
        // Its chat opened is looked at too.
        assert!(h.app.prefs.seen.contains_key("p") && !h.app.prefs.seen.contains_key("r"));
    }

    #[test]
    fn an_edge_held_still_stays_still() {
        fn held(h: &mut Harness<Window>, from: f32, wide: fn(&Harness<Window>) -> f32) {
            h.press_at((from, 400.0));
            for to in [from - 30.0, from - 64.0] {
                h.move_to((to, 400.0));
                let all: Vec<f32> = (0..6).map(|_| { h.frame(); wide(h) }).collect();
                assert!(all.iter().all(|w| *w == all[0]), "{all:?}");
            }
            h.release_at((from - 64.0, 400.0));
        }
        let mut h = with_tasks((1280, 820));
        let at = h.get(Role::Splitter, "清單的寬度").rect().x + 2.5;
        held(&mut h, at, |h| h.app.prefs.tasks);
        let mut h = sample();
        h.app.materials = Some(Tab::All);
        h.settle();
        held(&mut h, 897.5, |h| h.app.prefs.materials);
    }

    #[test]
    fn in_a_narrow_window_the_details_take_the_lists_place() {
        let mut h = with_tasks((900, 700));
        assert!(seen(&h, "任務頁重做") && !seen(&h, "到聊天看") && !seen(&h, "你交代的"));
        h.click(Role::Label, "任務頁重做");
        h.settle();
        assert!(seen(&h, "@claude · Recursion › dev · 正在做，這輪跑了 3 分") && !seen(&h, "看一下 分頁列"));
        h.click(Role::Button, "返回");
        h.settle();
        assert!(seen(&h, "看一下 分頁列"));
    }

    #[test]
    fn a_daemon_of_before_the_tasks_page_is_asked_once_and_no_error_is_shown() {
        let mut h = sample();
        h.app.open(crate::home::TASKS);
        h.settle();
        h.app.model.apply(json!({ "t": "error", "msg": "bad message: unknown variant `tasks`, expected one of `x`" }));
        h.settle();
        assert!(h.app.model.error.is_none() && seen(&h, "背景程式還是舊版，更新後就看得到任務"));
    }

    /// The Tasks page by matter, over two projects.
    fn with_matters(size: (u32, u32)) -> Harness<Window> {
        let mut h = with_projects(size);
        h.click(Role::Label, "清單");
        h.settle();
        h
    }

    fn with_projects(size: (u32, u32)) -> Harness<Window> {
        let mut h = with_tasks(size);
        let now = crate::look::now();
        let names = json!({ "a": { "alias": "claude", "kind": "claude" }, "b": { "alias": "codex", "kind": "codex" } });
        let steps = |all: &[(&str, &str)]| all.iter().map(|s| json!({ "text": s.0, "state": s.1 })).collect::<Vec<_>>();
        let round = |id: &str, from: &str, min: u64, summary: &str| json!({ "from": from, "msg": id, "at": now - min * 60_000, "title": "這輪", "summary": summary, "done": 2, "of": 2 });
        let done = |i: u64| json!({ "key": format!("d{i}"), "topic": format!("做完的 {i}"), "state": "done", "at": now - i * 7_200_000 - 9_000_000, "now": "已發出", "from": ["a"], "done": 2, "of": 2, "count": 1, "steps": steps(&[("修", "done"), ("發", "done")]), "rounds": [round(&format!("r{i}"), "a", 300, "已發出")] });
        let mut p = vec![
            json!({ "key": "board", "topic": "自訂看板", "state": "you", "at": now - 7_300_000, "now": "每一塊要用哪個樣子？", "from": ["a", "b"], "done": 1, "of": 4, "count": 3,
                "goal": { "seq": 3, "text": "> ↩#2\n> 舊的\n我想要一個要用時才產生的看板" }, "needs": { "text": "每一塊要用哪個樣子？", "of": ["A", "B+"], "from": "a", "msg": "m9" }, "last": { "from": "a", "msg": "m9" },
                "steps": steps(&[("新增一塊的流程", "done"), ("區塊的樣子", "todo"), ("寫開發計畫", "todo"), ("開發", "todo")]),
                "rounds": [round("b3", "a", 121, "畫了兩種樣子，建議 B+"), round("b2", "b", 180, "資料怎麼拿都查過了"), round("b1", "a", 240, "流程可以點了")] }),
            json!({ "key": "page", "topic": "任務頁重做", "state": "doing", "at": now, "since": now - 780_000, "now": "寫清單", "from": ["a"], "done": 1, "of": 3, "count": 1, "steps": steps(&[("看別人怎麼做", "done"), ("寫清單", "doing"), ("測試", "todo")]), "last": { "from": "a", "msg": "m8" }, "rounds": [{ "from": "a", "msg": "l", "at": now, "going": true, "title": "任務頁", "done": 1, "of": 3 }] }),
            json!({ "key": "login", "topic": "登入偶爾失敗", "state": "left", "at": now - 90_000_000, "now": "找原因", "from": ["b"], "done": 1, "of": 2, "count": 1, "steps": steps(&[("重現", "done"), ("找原因", "todo")]), "rounds": [round("g", "b", 1500, "重現了")] }),
        ];
        p.push(json!({ "key": "warn", "topic": "找警告的來源", "state": "cut", "at": now - 80_000_000, "now": "對照程式", "from": ["b"], "done": 1, "of": 3, "count": 1, "steps": steps(&[("看紀錄", "done"), ("對照程式", "doing"), ("修", "todo")]), "rounds": [round("w", "b", 1400, "")] }));
        p.extend((0..12).map(done));
        let ask = json!({ "id": "ask", "from": "b", "kind": "permission", "ts": 2, "tool": "Bash", "summary": "pnpm update", "detail": "pnpm update vite", "request_id": "r1", "state": "pending" });
        h.app.model.apply(json!({ "t": "tasks", "mark": "2", "chats": [
            { "panel": "p", "names": names, "matters": p, "days": (0..40).map(|i| json!([crate::look::today() - i, i * i % 37 * 12])).collect::<Vec<_>>(), "runs": [{ "n": 0, "from": "a", "status": "thinking", "since": now }], "rest": [{ "n": 1, "from": "b", "status": "idle", "at": now - 7_200_000 }] },
            { "panel": "q", "names": names, "matters": [{ "key": "pay", "topic": "更新套件", "state": "you", "at": now - 700_000, "since": now - 700_000, "from": ["b"], "done": 1, "of": 3, "count": 1, "permits": [ask], "steps": steps(&[("找過期的", "done"), ("安裝", "doing"), ("測試", "todo")]), "rounds": [] }] }] }));
        h.settle();
        h
    }

    #[test]
    fn the_first_view_is_the_projects_by_their_days_and_opened_by_their_chats() {
        let mut h = with_projects((1280, 800));
        // The sidebar has the same names.
        let over = |h: &mut Harness<Window>, name: &str| {
            let at = h.all(Role::Label).iter().filter(|x| x.name() == Some(name)).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            h.click_at((at.x + 4.0, at.y + 4.0));
            h.settle();
        };
        picture(&mut h, "projects");
        for there in ["Recursion", "網站改版", "讀書", "1 個聊天", "1 個執行中", "需要你 1", "0 則回覆"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(!seen(&h, "任務頁重做：寫清單"), "folded");
        // Beside its name: that is its page's.
        let unfold = |h: &mut Harness<Window>, name: &str| {
            let at = h.all(Role::Label).iter().filter(|x| x.name() == Some(name)).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            h.click_at((at.x + 260.0, at.y + 4.0));
            h.settle();
        };
        unfold(&mut h, "網站改版");
        assert!(seen(&h, "更新套件") || seen(&h, "等你允許：Bash"));
        // One at work is told by what it is on, not by an older question.
        unfold(&mut h, "Recursion");
        assert!(seen(&h, "任務頁重做：寫清單") && !seen(&h, "自訂看板：每一塊要用哪個樣子？"));
        picture(&mut h, "projects-open");
        h.resize(520, 900);
        h.settle();
        picture(&mut h, "projects-narrow");
        h.resize(1280, 800);
        h.settle();
        // A press opens its project, by the cards first.
        with_times(&mut h, Value::Null, json!([]));
        over(&mut h, "任務頁重做：寫清單");
        picture(&mut h, "project-home");
        for there in ["專案總覽", "正在做", "現在：寫清單", "需要你", "每一塊要用哪個樣子？", "每天回覆數", "最近文件", "樣稿", "擱著", "登入偶爾失敗"] {
            assert!(seen(&h, there), "{there}");
        }
    }

    /// `of`: the matter asked for, with its turns.
    fn with_times(h: &mut Harness<Window>, of: Value, turns: Value) {
        let now = crate::look::now();
        let min = |n: u64| now - n * 60_000;
        let span = |from: &str, key: &str, topic: &str, at: u64, to: u64| json!({ "from": from, "key": key, "topic": topic, "at": min(at), "to": min(to), "going": to == 0 });
        h.app.model.apply(json!({ "t": "task_times", "mark": of.to_string(), "of": of, "chats": [{ "panel": "p", "turns": turns,
            "docs": [{ "id": "d1", "title": "樣稿", "by": "a", "at": now }],
            "spans": [span("a", "d9", "做完的 9", 1500, 1440), span("b", "login", "登入偶爾失敗", 1480, 1478), span("a", "board", "自訂看板", 200, 130), span("b", "board", "自訂看板", 180, 150), span("a", "d0", "做完的 0", 120, 112), span("b", "page", "任務頁重做", 60, 52), span("a", "page", "任務頁重做", 90, 0)] }] }));
        h.settle();
    }

    #[test]
    fn an_answer_goes_to_who_asked_and_a_yes_only_to_what_is_shown_whole() {
        let mut h = with_projects((1280, 800));
        let now = crate::look::now();
        let names = json!({ "a": { "alias": "claude", "kind": "claude" }, "b": { "alias": "codex", "kind": "codex" }, "x": { "alias": "old", "kind": "codex", "gone": true } });
        let tell = |h: &mut Harness<Window>, from: &str, permits: Value| {
            h.app.model.apply(json!({ "t": "tasks", "mark": from, "chats": [{ "panel": "p", "names": names, "runs": [], "rest": [], "days": [], "matters": [
                { "key": "who", "topic": "誰來", "state": "you", "at": now, "now": "找誰？", "from": [from], "permits": permits, "needs": { "text": "找誰？", "of": ["@codex", "不用"], "from": from, "msg": "m9" } }] }] }));
            h.app.tasks.show("s", None);
            h.settle();
        };
        // One who left can't be told.
        tell(&mut h, "x", json!([]));
        assert!(h.find(Role::Button, "@codex").is_none() && h.find(Role::Button, "到聊天裡回答").is_some());
        let ask = |detail: &str| json!([{ "id": "ask", "from": "a", "kind": "permission", "ts": 2, "tool": "Bash", "summary": "rm", "detail": detail, "request_id": "r1", "state": "pending" }]);
        tell(&mut h, "a", ask("rm -r old\n…"));
        assert!(h.find(Role::Button, "允許").is_none() && h.find(Role::Button, "內容太長，到聊天裡看完再回答").is_some());
        tell(&mut h, "b", ask("rm -r old"));
        assert!(h.find(Role::Button, "允許").is_some() && seen(&h, "@claude 想要使用 Bash"));
        tell(&mut h, "a", json!([]));
        h.click(Role::Button, "@codex");
        h.settle();
        let out = sent(&h, "ws_send");
        assert_eq!((out.len(), &out[0]["to"], &out[0]["panel"], &out[0]["reply_to"]), (1, &json!("a"), &json!("p"), &json!("m9")));
        // What is picked and no longer there is no page of nothing, however narrow.
        h.resize(620, 800);
        h.app.tasks.pick_there("p", "gone");
        h.settle();
        assert!(seen(&h, "專案總覽"));
    }

    #[test]
    fn the_chart_opens_at_its_end_and_goes_where_the_hand_or_a_pick_takes_it() {
        let mut h = with_projects((1280, 800));
        with_times(&mut h, Value::Null, json!([]));
        h.app.tasks.show("s", None);
        h.settle();
        h.click(Role::Label, "時間圖");
        h.settle();
        let end = h.app.tasks.scrolled();
        assert!(end > 300.0, "{end}");
        // As a touchpad does it: a little each frame.
        for _ in 0..40 {
            h.scroll_at((900.0, 380.0), -5.0, 0.0);
        }
        h.settle();
        assert!(h.app.tasks.scrolled() < end - 150.0, "{} of {end}", h.app.tasks.scrolled());
        for _ in 0..100 {
            h.scroll_at((900.0, 380.0), 20.0, 0.0);
        }
        h.settle();
        assert!((h.app.tasks.scrolled() - end).abs() < 3.0, "{} of {end}", h.app.tasks.scrolled());
        // The latest of the rows is an old one's: the chart goes to its bar, and can be moved from there.
        let row = h.all(Role::Label).iter().filter(|x| x.name() == Some("做完的 9")).map(|x| x.rect()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((row.x + 4.0, row.y + 4.0));
        h.settle();
        assert!(h.app.tasks.scrolled() < 100.0, "{}", h.app.tasks.scrolled());
        for _ in 0..40 {
            h.scroll_at((700.0, 380.0), 5.0, 0.0);
        }
        h.settle();
        assert!(h.app.tasks.scrolled() > 100.0, "{}", h.app.tasks.scrolled());
    }

    #[test]
    fn a_project_shows_when_its_agents_were_on_what_and_what_one_came_to() {
        let mut h = with_projects((1280, 800));
        with_times(&mut h, Value::Null, json!([]));
        h.app.tasks.show("s", None);
        h.settle();
        h.click(Role::Label, "時間圖");
        h.settle();
        picture(&mut h, "project-times");
        for there in ["@claude", "@codex", "執行中", "任務頁重做", "自訂看板", "等你回答"] {
            assert!(seen(&h, there), "{there}");
        }
        let asked = |h: &Harness<Window>| h.app.model.tasks.asked_for();
        assert_eq!(asked(&h), Some((vec!["p".to_string()], None)));
        // The bar: the first with its name is the chart's.
        let bar = h.all(Role::Label).iter().filter(|x| x.name() == Some("任務頁重做")).map(|x| x.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((bar.x + 6.0, bar.y + 6.0));
        h.settle();
        assert_eq!(asked(&h), Some((vec!["p".to_string()], Some(("p".to_string(), "page".to_string())))));
        let steps = json!([{ "text": "看別人怎麼做", "state": "done" }, { "text": "寫清單", "state": "doing" }, { "text": "測試", "state": "todo" }]);
        let now = crate::look::now();
        with_times(&mut h, json!({ "panel": "p", "key": "page" }), json!([
            { "from": "a", "msg": "l", "at": now, "going": true, "took": 5_400_000, "title": "重做任務頁", "summary": "", "steps": steps },
            { "from": "b", "msg": "k", "at": now - 3_000_000, "going": false, "took": 480_000, "title": "複查", "summary": "沒有問題", "steps": [{ "text": "看程式", "state": "done" }] },
            { "from": "b", "msg": "j", "at": now - 4_000_000, "going": false, "took": 60_000, "title": "", "summary": "先看三種做法", "steps": [], "asked": "有哪些做法？" }]));
        picture(&mut h, "project-details");
        for there in ["2 個 task，最近的在上面", "重做任務頁", "1/3", "複查", "誰做的", "1 小時 30 分", "9 分", "其他對話 1 則", "測試"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(!seen(&h, "看程式") && !seen(&h, "先看三種做法"), "folded");
        h.click(Role::Label, "複查");
        h.settle();
        assert!(seen(&h, "看程式") && seen(&h, "結果：沒有問題"));
        h.resize(620, 900);
        h.settle();
        picture(&mut h, "project-details-narrow");
        h.key(Key::Escape);
        h.settle();
        picture(&mut h, "project-times-narrow");
        assert!(!seen(&h, "誰做的") && h.find(Role::Button, "打開聊天").is_some());
        // The page's, not the chat of that name.
        let at = h.all(Role::Label).iter().filter(|x| x.name() == Some("首頁")).map(|x| x.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((at.x + 4.0, at.y + 4.0));
        h.settle();
        picture(&mut h, "project-home-narrow");
        h.click(Role::Label, "專案總覽");
        h.settle();
        assert!(!seen(&h, "每天回覆數") && seen(&h, "網站改版"));
    }

    #[test]
    fn matters_are_listed_by_what_waits_first_and_what_is_done_folds() {
        let mut h = with_matters((1440, 900));
        picture(&mut h, "matters");
        for there in ["自訂看板", "每一塊要用哪個樣子？", "等你允許：Bash", "寫清單", "找原因", "1/4", "等你 2"] {
            assert!(seen(&h, there), "{there}");
        }
        assert!(!seen(&h, "做完的 9") && !seen(&h, "寫開發計畫"));
        let y = |h: &Harness<Window>, name: &str| h.all(Role::Label).iter().find(|x| x.name() == Some(name)).unwrap().rect().y;
        assert!(y(&h, "更新套件") < y(&h, "自訂看板") && y(&h, "自訂看板") < y(&h, "任務頁重做") && y(&h, "任務頁重做") < y(&h, "登入偶爾失敗") && y(&h, "登入偶爾失敗") < y(&h, "做完的 0"));
        h.click(Role::Button, "再顯示 4 件做完的");
        h.settle();
        assert!(seen(&h, "做完的 9"));
        h.click(Role::Label, "看板");
        h.settle();
        picture(&mut h, "matters-board");
        assert!(seen(&h, "待辦事項") && seen(&h, "做完了"));
    }

    #[test]
    fn what_was_broken_off_is_kept_out_of_the_backlog_which_can_be_emptied() {
        let mut h = with_matters((1440, 900));
        assert!(!seen(&h, "找警告的來源"));
        h.click(Role::Label, "看板");
        h.settle();
        assert!(!seen(&h, "找警告的來源") && seen(&h, "登入偶爾失敗"));
        h.click(Role::Button, "中斷的 1 件");
        h.settle();
        picture(&mut h, "matters-cut");
        assert!(seen(&h, "找警告的來源"));
        h.click(Role::Button, "全部算做完");
        h.settle();
        assert_eq!(sent(&h, "matter_close"), [json!({ "t": "matter_close", "panel": "p", "key": "login", "over": true })]);
        h.click(Role::Button, "收起中斷的");
        h.settle();
        assert!(!seen(&h, "找警告的來源"));
        // In the list too, with the step it was at.
        h.click(Role::Label, "清單");
        h.settle();
        h.click(Role::Button, "中斷的 1 件");
        h.settle();
        h.click(Role::Label, "找警告的來源");
        h.settle();
        assert!(seen(&h, "中斷在這一步"));
    }

    #[test]
    fn what_waits_is_answered_where_it_stands() {
        let mut h = with_matters((1440, 900));
        h.click(Role::Label, "等你 2");
        h.settle();
        picture(&mut h, "matters-you");
        assert!(seen(&h, "pnpm update vite") && !seen(&h, "任務頁重做"));
        h.click(Role::Button, "B+");
        h.settle();
        assert_eq!(sent(&h, "ws_send"), [json!({ "t": "ws_send", "panel": "p", "text": "@claude B+", "to": "a", "reply_to": "m9", "reply_quote": "每一塊要用哪個樣子？" })]);
        assert!(seen(&h, "等你 1") && !seen(&h, "每一塊要用哪個樣子？"));
        h.click(Role::Button, "允許");
        h.settle();
        assert_eq!(sent(&h, "ws_perm").len(), 1);
        assert!(seen(&h, "沒有事情在等你"));
    }

    #[test]
    fn a_matter_opened_tells_its_goal_where_it_is_and_its_rounds() {
        let mut h = with_matters((1440, 900));
        h.click(Role::Label, "自訂看板");
        h.settle();
        picture(&mut h, "matters-open");
        for there in ["我想要一個要用時才產生的看板", "卡在這一步", "寫開發計畫", "做過的 3 輪", "畫了兩種樣子，建議 B+"] {
            assert!(seen(&h, there), "{there}");
        }
        h.click(Role::Label, "資料怎麼拿都查過了");
        h.settle();
        let ask = sent(&h, "task_turn").pop().unwrap();
        assert_eq!((&ask["panel"], &ask["from"], &ask["msg"]), (&json!("p"), &json!("b"), &json!("b2")));
        h.app.model.apply(json!({ "t": "task_turn", "mark": "1", "panel": "p", "from": "b", "msg": "b2", "asked": { "text": "資料從哪來" }, "messages": [{ "id": "b2", "from": "b", "kind": "text", "ts": 5, "text": "都查過了。" }] }));
        h.settle();
        assert!(seen(&h, "資料從哪來") && seen(&h, "都查過了。"));
        // Along the list, over by the human's word, and shut.
        h.key(Key::Down);
        h.settle();
        assert!(seen(&h, "任務頁重做") && !seen(&h, "卡在這一步") && seen(&h, "正在做"));
        h.click(Role::Button, "算做完");
        h.settle();
        assert_eq!(sent(&h, "matter_close"), [json!({ "t": "matter_close", "panel": "p", "key": "page", "over": true })]);
        h.key(Key::Escape);
        h.settle();
        assert!(!seen(&h, "正在做") && seen(&h, "現在怎樣"));
    }

    #[test]
    fn words_selected_stay_in_the_part_they_began_in() {
        let mut h = sample();
        let said: Vec<_> = (0..12).map(|i| json!({ "from": "a", "text": format!("旁邊的話 {i}"), "ts": 1_766_000_000_000u64 })).collect();
        h.app.got(json!({ "t": "ws_thread", "panel": "p", "thread": { "id": "th", "num": 1, "msg": "2", "quote": "上下文", "agent": "a", "fork": "f", "status": "waiting", "updated": 1, "messages": said } }));
        h.app.materials = Some(Tab::Threads);
        h.app.mat.show(Thing::Thread("th".into()));
        h.settle();
        let words = |h: &Harness<Window>, side: bool| -> Vec<cpui::Rect> {
            let mut all: Vec<_> = h.all(Role::Label).into_iter().filter(|e| e.name().is_some_and(|n| n.starts_with("旁邊的話") == side && (side || n.starts_with("先保留大家") || n.starts_with("我會再測一次")))).map(|e| e.rect()).filter(|r| r.y > if side { 120.0 } else { 60.0 } && r.bottom() < 700.0).collect();
            all.sort_by(|a, b| a.y.total_cmp(&b.y));
            all
        };
        let (chat, side) = (words(&h, false), words(&h, true));
        let (first, last) = (chat[0], chat[chat.len() - 1]);
        assert!(side.len() > 4 && last.y > first.bottom() + 40.0, "{chat:?} {side:?}");
        // Down the chat, between its paragraphs too, where the words beside it are as near.
        let mut y = first.bottom();
        while y < last.bottom() {
            h.drag_at((first.x + 2.0, first.y + 6.0), (first.x + 60.0, y));
            h.settle();
            let got = h.app.picked.clone();
            assert!(!got.contains("旁邊的話"), "at {y}: {got}");
            y += 5.0;
        }
        assert!(h.app.picked.clone().contains("我會再測"), "over several messages of the chat");
        // And down the materials, none of the chat's; the chat's menu isn't about them.
        let (first, last) = (side[0], side[side.len() - 1]);
        h.drag_at((first.x + 2.0, first.y + 4.0), (last.right() - 1.0, last.y + 8.0));
        h.settle();
        let got = h.app.picked.clone();
        assert!(got.lines().count() == side.len() && got.lines().all(|l| l.starts_with("旁邊的話") || l.starts_with("邊的話")), "{got}");
        assert!(h.app.selected.is_none(), "no message of the chat is quoted for them");
    }

    #[test]
    fn words_over_two_paragraphs_are_quoted_whole() {
        let mut h = sample();
        h.settle();
        let one = h.find(Role::Label, "先保留大家熟悉的位置。左邊切換專案，中間看對話，右邊按需要打開素材。").unwrap().rect();
        let two = h.find(Role::Label, "草稿跟著聊天走。從 dev 切到 release，再回來時，文字和引用都應該還在。").unwrap().rect();
        assert!(two.y > one.y);
        h.press_at((one.x + 1.0, one.y + 8.0));
        h.move_to((one.x + 60.0, one.y + 20.0));
        h.move_to((one.x + 400.0, one.y + 44.0));
        assert!(h.app.selected.is_none(), "no menu while it is dragged");
        h.release_at((one.x + 400.0, one.y + 44.0));
        h.settle();
        let s = h.app.selected.clone().expect("selected");
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("select");
        }
        assert_eq!((s.msg.as_str(), s.text.starts_with("先保留") && s.text.contains("同一個聊天")), ("2", true), "{s:?}");
        h.click(Role::Label, "引用回覆");
        h.settle();
        assert!(h.app.drafts["p"].text.starts_with("> ↩#2 @claude\n> 先保留"), "{}", h.app.drafts["p"].text);
        assert!(h.app.selected.is_none());
    }

    #[test]
    fn a_name_is_picked_after_an_at() {
        let mut h = sample();
        h.settle();
        h.type_text("問 @co");
        h.settle();
        assert_eq!(h.app.mention.names, ["codex"]);
        h.key(Key::Enter);
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "問 @codex ");
        h.type_text("@");
        h.settle();
        assert_eq!(h.app.mention.names, ["claude", "codex", "all"]);
        h.key(Key::Escape);
        h.settle();
        assert!(h.app.mention.names.is_empty());
    }

    #[test]
    fn a_long_name_to_pick_is_on_one_line() {
        let mut h = sample();
        let long = "codex-with-a-name-far-too-long-for-the-menu-it-is-in";
        for name in ["codex-astra-6-3", long] {
            let m = &mut h.app.model.chats.get_mut("p").unwrap().members[1];
            (m.alias, m.model) = (name.into(), "gpt-6.3-astra".into());
            h.settle();
            h.type_text("@");
            h.settle();
            let of = |t: &str| h.all(Role::Label).into_iter().filter(|e| e.name() == Some(t)).map(|e| e.rect()).last().unwrap_or_else(|| panic!("no {t}"));
            let (one, two, all) = (of("@claude"), of(&format!("@{name}")), of("@all"));
            assert!((one.h - two.h).abs() < 1.0 && two.bottom() <= all.y, "{one:?} {two:?} {all:?}");
            picture(&mut h, if name == long { "mention-longer" } else { "mention-long" });
            h.key(Key::Escape);
            h.key(Key::Backspace);
            h.settle();
        }
    }

    #[test]
    fn the_panel_is_as_wide_as_its_edge_is_dragged() {
        let mut h = sample();
        h.app.materials = Some(Tab::All);
        h.settle();
        h.drag_at((897.5, 400.0), (797.5, 400.0));
        h.settle();
        assert!((478.0..486.0).contains(&h.app.prefs.materials), "{}", h.app.prefs.materials);
    }

    #[test]
    fn enter_that_ends_a_word_of_the_input_method_sends_nothing() {
        let mut h = sample();
        h.settle();
        h.type_text("好");
        h.compose("ㄋㄧ");
        h.key(Key::Enter);
        assert_eq!(h.app.drafts["p"].text, "好");
        h.compose("");
        h.type_text("你");
        assert_eq!(h.app.drafts["p"].text, "好你");
    }

    #[test]
    fn what_an_agent_asks_for_is_shown_and_then_how_it_was_answered() {
        let mut h = sample();
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "9", "seq": 9, "from": "a", "kind": "permission", "request_id": "r", "tool": "Bash", "detail": "cargo test", "state": "pending" } }));
        h.settle();
        assert!(h.find(Role::Label, "cargo test").is_some(), "what is allowed is shown");
        h.click(Role::Button, "允許");
        h.app.model.apply(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "9", "seq": 9, "from": "a", "kind": "permission", "request_id": "r", "tool": "Bash", "summary": "cargo test", "state": "allowed" } }));
        h.settle();
        assert!(h.find(Role::Button, "允許").is_none() && h.find(Role::Label, "已允許").is_some());
    }

    #[test]
    fn the_members_and_the_other_menus_open() {
        let mut h = sample();
        h.settle();
        h.click_at((1040.0, 779.0));
        h.settle();
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some("靜音")));
        h.key(Key::Escape);
        h.settle();
        h.click(Role::Button, "發起投票：每個 agent 選一個並附理由");
        h.settle();
        assert!(h.find(Role::Button, "發起投票").is_some());
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("poll");
        }
    }

    #[test]
    fn the_whole_is_drawn_larger_and_smaller_by_the_apps_steps() {
        let mut h = sample();
        h.settle();
        h.shortcut(Shortcut::command('='));
        h.settle();
        assert_eq!(h.app.prefs.zoom, 1.1);
        h.shortcut(Shortcut::command('0'));
        h.shortcut(Shortcut::command('-'));
        h.settle();
        assert_eq!(h.app.prefs.zoom, 0.9);
        assert!(h.find(Role::Label, "同一個聊天裡，兩位 agent 各自保留上下文。").is_some());
    }

    #[test]
    fn the_sidebar_lists_chats_alone_and_counts_what_was_closed() {
        let mut h = sample();
        h.app.model.closed = (0..58).map(|i| crate::model::Closed { id: i.to_string(), what: "x".into(), ..Default::default() }).collect();
        h.settle();
        assert!(h.find(Role::Label, "58").is_some());
        assert!(h.find(Role::Label, "專案").is_some());
        h.click_at((224.0, 20.0));
        h.settle();
        assert!(h.app.prefs.flat);
        h.app.model.closed.push(crate::model::Closed { id: "new".into(), what: "x".into(), ..Default::default() });
        h.settle();
        assert_eq!(h.app.prefs.closed_seen.as_ref().unwrap().len(), 58, "the new one isn't seen yet");
        h.click(Role::Button, "最近關閉");
        h.settle();
        assert_eq!(h.app.prefs.closed_seen.as_ref().unwrap().len(), 59);
    }

    #[test]
    fn a_plan_opens_and_goes_back_and_a_marked_word_is_bold() {
        let mut h = sample();
        h.app.materials = Some(Tab::Tasks);
        h.settle();
        h.click(Role::Label, "CPUI 介面驗收");
        h.settle();
        assert!(h.find(Role::Label, "等 2").is_some(), "the third waits for the second");
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() {
            h.assert_snapshot("detail");
        }
        let head = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("CPUI 介面驗收")).map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((head.x + 3.0, head.y + 3.0));
        h.settle();
        assert!(h.find(Role::Label, "等 2").is_none());
        h.app.materials = None;
        h.app.formats = true;
        h.settle();
        h.click_at((500.0, 750.0));
        h.type_text("ab");
        h.shortcut(cpui::Shortcut::command('a'));
        h.click(Role::Button, "粗體");
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "**ab**");
        h.click(Role::Button, "粗體");
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "ab");
    }

    #[test]
    fn a_click_on_the_panel_does_not_reach_the_chat_below_it() {
        let mut h = sample();
        h.app.materials = Some(Tab::Tasks);
        h.settle();
        h.click_at((1000.0, 780.0));
        h.click_at((1100.0, 400.0));
        h.settle();
        assert!(h.app.materials.is_some() && h.app.selected.is_none());
        assert!(h.find(Role::Label, "@claude（靜音）").is_none() && h.find(Role::Button, "靜音").is_none(), "the members' button lies under it");
        // Beside it the chat is still used.
        h.click_at((500.0, 750.0));
        h.settle();
        h.type_text("x");
        assert_eq!(h.app.drafts["p"].text, "x");
    }

    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }

    fn recap(id: u64, chat: &str, from: u64, to: u64, title: &str) -> Value {
        let chapters = if title.is_empty() { json!([]) } else { json!([{ "title": "決定改用 CPUI", "desc": "不再用 WebKit，記憶體要壓在 300 MB [3]。", "from": from, "to": from + 5, "marks": [{ "kind": "decision", "text": "只用 CPUI 加 Blitz", "at": 3, "proposed_at": 2, "agreed_at": 3, "why": "WebKit 太吃記憶體", "files": ["src/main.rs", "src/view.rs"] }, { "kind": "todo", "text": "補上知識頁", "at": 4 }] }, { "title": "白板接上", "desc": "", "from": from + 6, "to": to, "marks": [] }]) };
        json!({ "id": id, "project": "s", "chat": chat, "chat_label": "dev", "from": from, "to": to, "count": to - from + 1, "start": 1_790_000_000_000u64, "end": 1_790_003_600_000u64, "created": 1_790_003_700_000u64, "by": "claude", "opening": "先弄出一版？", "closing": "好了", "title": title, "summary": if title.is_empty() { "" } else { "把原本的網頁介面換成原生視窗，記憶體少了一半以上。" }, "chapters": chapters, "glossary": if title.is_empty() { json!([]) } else { json!([{ "name": "CPUI", "desc": "原生介面的工具箱", "aliases": [], "sources": ["p:3"] }]) } })
    }

    /// The chat with two stretches put away, a third one of another chat, and its Wiki.
    fn with_recaps(h: &mut Harness<Window>) {
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "first": 21, "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "recaps": [{ "id": 1, "from": 1, "to": 12 }, { "id": 2, "from": 13, "to": 20 }], "messages": [msg("m21", 21, "you", "text", "繼續"), msg("m22", 22, "a", "text", "好的，接著做。")] } }));
        h.settle();
    }

    fn answer(h: &mut Harness<Window>) {
        h.app.model.apply(json!({ "t": "recap_index", "panel": "p", "recaps": [recap(1, "p", 1, 12, "換成原生視窗"), recap(2, "p", 13, 20, ""), recap(3, "other", 1, 9, "另一個聊天的事")] }));
        h.app.model.apply(json!({ "t": "decisions", "project": "s", "chat": "p", "sorted": true, "upto": 12, "sorted_recaps": [1], "chapters": ["介面", "儲存"], "terms": [{ "name": "CPUI", "desc": "原生介面", "aliases": ["原生 UI"], "sources": [{ "recap": 1, "at": 3 }], "recaps": [1] }], "unread": 0, "items": [
            { "id": "d1", "at": 3, "recap": 1, "recap_title": "換成原生視窗", "chat": "p", "text": "視窗用 CPUI 畫，不用 WebKit", "status": "in_force", "chapter": "介面", "important": true },
            { "id": "d2", "at": 2, "recap": 1, "recap_title": "換成原生視窗", "chat": "p", "text": "文件用 WebKit 顯示", "status": "replaced", "by": "d1", "why": "改用 Blitz", "chapter": "介面" },
            { "id": "d3", "at": 5, "recap": 1, "recap_title": "換成原生視窗", "chat": "p", "text": "偏好存在 cpui.json", "status": "in_force", "chapter": "儲存", "pending": { "kind": "no_yes", "why": "" } }] }));
        h.app.model.apply(json!({ "t": "knowledge", "scopes": { "s": ["BBU"] }, "refs": { "p": [{ "id": "i1", "v": 1 }] }, "rules": { "create": "ask", "update": "ask", "delete": "auto" }, "chats": { "p": { "state": "open", "name": "dev" }, "other": { "state": "closed", "name": "舊聊天", "closed": "c9" } },
            "items": [
                { "id": "i1", "kind": "conn", "name": "訂單資料庫", "group": "", "tags": ["prod"], "fields": [{ "key": "engine", "label": "種類", "type": "select", "value": "Postgres" }, { "key": "host", "label": "主機:port", "type": "text", "value": "db.local:5432" }, { "key": "password", "label": "密碼", "type": "secret", "value": "", "kept": true }], "body": "psql -h db.local orders", "version": 3, "created": 1, "updated": 1_790_000_000_000u64, "by": "claude", "verified": 0 },
                { "id": "i2", "kind": "note", "name": "發版步驟", "group": "BBU/流程", "tags": [], "fields": [], "body": "## 步驟\n\n1. 先**測試**\n2. 再打包\n\n| 步驟 | 說明 |\n|---|---|\n| 測試 | 這一格寫得很長，長到抽屜裡一行放不下，所以要換行，不能把整個抽屜撐寬 |", "version": 1, "created": 1, "updated": 1_790_000_000_000u64, "by": "", "verified": 0 },
                { "id": "i3", "kind": "source", "name": "日報表", "group": "BBU", "tags": ["報表"], "fields": [], "body": "", "version": 2, "created": 1, "updated": 1_600_000_000_000u64, "by": "", "verified": 0 },
                { "id": "i4", "kind": "note", "name": "丟掉的", "group": "", "tags": [], "fields": [], "body": "x", "version": 1, "created": 1, "updated": 1_790_000_000_000u64, "by": "", "verified": 0, "deleted": 1_790_000_000_000u64, "deleted_by": "claude" }],
            "recaps": [{ "key": "r:s/1", "project": "s", "project_name": "Recursion", "group": "Recursion", "recap": recap(1, "p", 1, 12, "換成原生視窗") }, { "key": "r:s/3", "project": "s", "project_name": "Recursion", "group": "Recursion", "recap": recap(3, "other", 1, 9, "") }],
            "decisions": [{ "key": "w:s", "project": "s", "project_name": "Recursion", "chat": "p", "group": "Recursion", "in_force": 2, "replaced": 1, "built": 1_790_000_000_000u64, "sorted": true }],
            "memory": [{ "key": "m:s", "project": "s", "project_name": "Recursion", "group": "Recursion", "updated": 1_790_000_000_000u64, "lessons": 1, "notes": 0, "events": 1 }] }));
        h.settle();
    }

    #[test]
    fn a_chat_is_put_away_only_on_a_yes() {
        let mut h = window(vec![msg("a", 4, "you", "text", "hi"), msg("b", 5, "a", "text", "yo")]);
        let ask = |h: &mut Harness<Window>, upto| {
            h.app.acts.push(Act::Archive { panel: "p".into(), upto });
            h.advance(Duration::from_millis(600));
        };
        ask(&mut h, Some(4));
        picture(&mut h, "know_archive");
        assert!(h.app.recaps.asking.is_some());
        h.click(Role::Button, "取消");
        h.advance(Duration::from_millis(600));
        assert!(sent(&h, "recap_clear").is_empty());
        ask(&mut h, None);
        h.click(Role::Button, "封存");
        h.advance(Duration::from_millis(600));
        assert_eq!(sent(&h, "recap_clear"), [json!({ "t": "recap_clear", "panel": "p", "upto": 5, "summarize": false, "compact": false })]);
        assert_eq!(h.app.materials, Some(Tab::Know), "its card is shown");
        // Not under an agent's hands.
        h.app.model.apply(json!({ "t": "ws_member", "panel": "p", "member": { "id": "a", "alias": "claude", "status": "working" } }));
        ask(&mut h, None);
        h.click(Role::Button, "知道了");
        h.advance(Duration::from_millis(600));
        assert_eq!(sent(&h, "recap_clear").len(), 1);
    }

    #[test]
    fn recaps_are_read_summed_up_and_saved_beside_the_chat() {
        let mut h = window(vec![]);
        with_recaps(&mut h);
        assert!(h.find(Role::Label, "聊天訊息已封存 #13–#20").is_some(), "where the last was");
        h.click(Role::Button, "全部");
        h.settle();
        assert_eq!(sent(&h, "recap_index").len(), 1, "asked for once");
        answer(&mut h);
        picture(&mut h, "know_recaps");
        h.click(Role::Button, "總結");
        h.settle();
        assert_eq!(sent(&h, "recap_summarize"), [json!({ "t": "recap_summarize", "panel": "p", "id": 2 })]);
        h.app.model.apply(json!({ "t": "recap_pending", "panel": "p", "id": 2, "from": 13, "to": 20 }));
        let d = recap(2, "p", 13, 20, "白板與知識");
        h.app.model.apply(json!({ "t": "recap_draft", "panel": "p", "id": 2, "from": 13, "to": 20, "by": "claude", "draft": { "title": d["title"], "summary": d["summary"], "chapters": d["chapters"], "glossary": d["glossary"] } }));
        h.app.model.books.making.get_mut("p").unwrap().open = true;
        h.settle();
        picture(&mut h, "know_draft");
        h.app.model.books.making.get_mut("p").unwrap().open = false;
        h.settle();
        h.click(Role::Button, "存檔");
        h.settle();
        let saved = sent(&h, "recap_save");
        assert_eq!((saved.len(), saved[0]["draft"]["title"].as_str()), (1, Some("白板與知識")));
    }

    /// What the daemon would answer to the last search asked for.
    fn find(h: &mut Harness<Window>, q: &str, hits: Vec<Value>) {
        h.advance(Duration::from_millis(300));
        crate::sys::thread::sleep(Duration::from_millis(260));
        h.settle();
        let ask = sent(h, "ws_find").pop().unwrap();
        assert_eq!(ask["query"], q);
        h.app.model.apply(json!({ "t": "ws_found", "panel": "p", "query": q, "who": ask["who"], "tools": ask["tools"], "n": hits.len(), "hits": hits }));
        h.settle();
    }

    #[test]
    fn words_are_looked_for_in_the_chat_and_gone_to() {
        let hit = |id: &str, seq: u64, from: &str, text: &str, recap: Option<u64>| json!({ "id": id, "seq": seq, "ts": 1_790_000_000_000u64, "from": from, "kind": "text", "text": text, "recap": recap });
        let far = format!("{}\n\n這裡的捲軸要快\n\n```rust\nlet 捲軸 = 1;\n```", "很長的一段話。\n\n".repeat(60));
        let mut all: Vec<Value> = (100..200).map(|i| msg(&i.to_string(), i, "you", "text", if i == 199 { "**捲軸**很卡 Scroll" } else { "別的話" })).collect();
        all[50] = msg("150", 150, "a", "text", &far);
        let mut h = window(all);
        h.app.model.chats.get_mut("p").unwrap().older = 99;
        h.settle();
        h.shortcut(Shortcut::command('f'));
        h.settle();
        assert_eq!(h.app.materials, Some(Tab::Find));
        h.type_text("捲軸");
        h.settle();
        assert!(sent(&h, "ws_find").is_empty(), "not while it is written");
        find(&mut h, "捲軸", vec![hit("r", 3, "you", "舊的捲軸", Some(7)), hit("20", 20, "a", "更早的捲軸", None), hit("150", 150, "a", "這裡的捲軸要快", None), hit("199", 199, "you", "捲軸很卡 Scroll", None)]);
        assert!(shows(&h, "– / 3") && shows(&h, "已封存的（點開看）") && h.app.find.at.is_none());
        h.key(Key::Enter);
        h.settle();
        assert!(shows(&h, "3 / 3"));
        picture(&mut h, "find");
        // Up in a long answer: to the words, not to its beginning.
        h.key(Key::Enter);
        h.settle();
        assert!(shows(&h, "2 / 3") && h.app.find.jump.is_none());
        picture(&mut h, "find_up");
        let y = h.all(Role::Label).iter().find(|e| e.name().is_some_and(|n| n.contains("這裡的捲軸要快")) && e.rect().x < 700.0).map(|e| e.rect().y);
        assert!(y.is_some_and(|y| (60.0..600.0).contains(&y)), "{y:?}");
        // Not fetched yet.
        h.click(Role::Button, "上一個");
        h.settle();
        let ask = sent(&h, "ws_messages").pop().unwrap();
        assert_eq!((&ask["before"], &ask["from"]), (&json!(100), &json!(20)));
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": (1..100).map(|i| msg(&i.to_string(), i, "a", "text", if i == 20 { "更早的捲軸" } else { "舊話" })).collect::<Vec<_>>(), "older": 0 }));
        h.settle();
        assert!(shows(&h, "1 / 3") && h.app.find.jump.is_none() && h.app.at.0 < h.app.at.1 / 2.0, "{:?}", h.app.at);
        picture(&mut h, "find_far");
        h.click(Role::Button, "下一個");
        h.click(Role::Button, "下一個");
        h.click(Role::Button, "下一個");
        h.settle();
        assert!(shows(&h, "1 / 3"), "past the last, the first");
        // One's own only.
        h.click(Role::TextInput, "在這個聊天裡找");
        let you = h.all(Role::Label).iter().filter(|e| e.name() == Some("你")).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        h.click_at((you.x + 4.0, you.y + 4.0));
        find(&mut h, "捲軸", vec![hit("199", 199, "you", "捲軸很卡 Scroll", None)]);
        assert_eq!(sent(&h, "ws_find").pop().unwrap()["who"], "you");
        h.click(Role::TextInput, "在這個聊天裡找");
        h.key(Key::Escape);
        h.advance(Duration::from_secs(1));
        h.settle();
        assert!(h.app.materials.is_none() && h.app.model.found.is_none() && h.app.find.want.query == "捲軸");
    }

    #[test]
    fn whatever_is_gone_to_the_materials_stay_where_they_are() {
        let wide = "很長的一行".repeat(60);
        let of = |i: u64| match i % 6 {
            0 => format!("捲軸\n\n```rust\nlet a = \"{wide}\";\n```"),
            1 => format!("捲軸\n\n| 一 | 二 | 三 |\n|---|---|---|\n| {} | {} | {} |", &wide[..240], &wide[..240], &wide[..240]),
            2 => format!("捲軸\n\n```openui\nroot = Table([\"一\", \"二\", \"三\"], [[\"{}\", \"{}\", \"{}\"]])\n```", &wide[..240], &wide[..240], &wide[..240]),
            3 => format!("捲軸 {}", "a_name_that_is_never_broken".repeat(20)),
            4 => format!("捲軸\n\n```\n捲軸 {wide}\n```\n\n1. 一\n   - 二\n     - `{}`", "x".repeat(200)),
            _ => "捲軸".into(),
        };
        for wide in [1100, 1500] {
            let mut h = window((1..61).map(|i| msg(&i.to_string(), i, if i % 7 == 0 { "you" } else { "a" }, "text", &of(i))).collect());
            h.resize(wide, 700);
            h.settle();
            h.shortcut(Shortcut::command('f'));
            h.settle();
            h.type_text("捲軸");
            find(&mut h, "捲軸", (1..61).map(|i| json!({ "id": i.to_string(), "seq": i, "ts": 1, "from": "a", "kind": "text", "text": "捲軸" })).collect());
            let place = |h: &Harness<Window>| h.find(Role::TextInput, "在這個聊天裡找").unwrap().rect();
            let was = place(&h);
            assert!(was.right() < wide as f32, "{was:?}");
            for i in 0..60 {
                h.click(Role::Button, "上一個");
                h.settle();
                let (now, copy) = (place(&h), h.all(Role::Button).iter().filter(|b| b.name() == Some("複製")).map(|b| b.rect().right()).fold(0.0, f32::max));
                assert!(now == was && copy <= was.x, "{wide}, {i}: {now:?}, was {was:?}; code to {copy}");
            }
        }
    }

    #[test]
    fn the_map_goes_back_to_what_was_said_and_shows_what_is_read() {
        let (up, down) = ("地圖：說過的事，點了回到那裡", "素材：討論串、文件、任務、投票");
        let point = |seq: u64, topic: &str, text: &str, summary: &str| json!({ "id": seq.to_string(), "seq": seq, "ts": 1_790_000_000_000u64 + seq * 60_000, "topic": topic, "text": text, "summary": summary });
        let say = |i: u64| msg(&i.to_string(), i, if i % 10 == 0 { "you" } else { "a" }, "text", &if i % 10 == 0 { format!("第 {i} 件事") } else { "做好了。\n\n".repeat(6) });
        let mut h = window((100..200).map(say).collect());
        h.app.model.chats.get_mut("p").unwrap().older = 99;
        h.settle();
        let side = h.find(Role::Button, down).unwrap().rect();
        assert!(h.find(Role::Button, up).unwrap().rect().x > side.x, "at the far right");
        h.click(Role::Button, up);
        h.settle();
        assert_eq!((h.app.materials, sent(&h, "ws_map").len()), (Some(Tab::Map), 1));
        let all: Vec<Value> = (2..20).map(|i| point(i * 10, ["拖檔案", "瀏覽器版", "發版"][i as usize / 7], &format!("第 {} 件事，說得長一點看它怎麼被截斷，一行放不下的時候", i * 10), if i == 19 { "" } else { "做好了，在 dev 試過" })).collect();
        h.app.model.apply(json!({ "t": "ws_map", "panel": "p", "points": all }));
        h.settle();
        assert_eq!(sent(&h, "ws_map").len(), 1, "asked once");
        assert!(shows(&h, "發版") && h.app.mat.map.line(&h.app.model.maps["p"]) == Some(190), "at the end, the last");
        picture(&mut h, "map");
        // To one that is there; the list stays open.
        let press = |h: &mut Harness<Window>, n: u64| {
            let r = h.all(Role::Label).iter().find(|e| e.name().is_some_and(|t| t.starts_with(&format!("第 {n} 件事，"))) && e.rect().x > 600.0).map(|e| e.rect()).unwrap();
            h.click_at((r.x + 20.0, r.y + 5.0));
            h.settle();
        };
        let seen = |h: &Harness<Window>, n: u64| h.all(Role::Label).iter().any(|e| e.name() == Some(&format!("第 {n} 件事")) && (40.0..600.0).contains(&e.rect().y));
        press(&mut h, 150);
        assert!(seen(&h, 150) && h.app.find.jump.is_none() && h.app.materials == Some(Tab::Map));
        assert_eq!(h.app.mat.map.line(&h.app.model.maps["p"]), Some(150));
        picture(&mut h, "map_gone");
        // Told whole when pressed; pressed again, cut.
        let high = |h: &Harness<Window>, n: u64| h.all(Role::Label).iter().find(|e| e.name().is_some_and(|t| t.starts_with(&format!("第 {n} 件事，")))).map(|e| e.rect().h);
        let (one, cut) = (high(&h, 150).unwrap(), high(&h, 160).unwrap());
        assert!(one > cut * 1.5, "{one} {cut}");
        press(&mut h, 150);
        assert_eq!(high(&h, 150), Some(cut));
        // Only the topic read is open; another is opened, and shut, by its name.
        assert!(high(&h, 100).is_none() && shows(&h, "瀏覽器版"));
        h.click(Role::Label, "瀏覽器版");
        h.settle();
        assert!(high(&h, 100).is_some() && high(&h, 150).is_some());
        picture(&mut h, "map_two");
        // Going to one of it, the topic read before stays open: what was pressed stays where it is.
        let at = |h: &Harness<Window>| h.all(Role::Label).iter().find(|e| e.name().is_some_and(|t| t.starts_with("第 140 件事，"))).map(|e| e.rect().y);
        let was = at(&h);
        press(&mut h, 140);
        assert!(was.is_some() && at(&h) == was);
        h.click(Role::Label, "瀏覽器版");
        h.settle();
        assert!(high(&h, 100).is_none());
        // One that has to be fetched.
        h.app.model.maps.get_mut("p").unwrap().truncate(9);
        h.settle();
        h.click(Role::Button, "全部展開");
        h.settle();
        assert!(h.find(Role::Button, "全部收起").is_some());
        press(&mut h, 20);
        let ask = sent(&h, "ws_messages").pop().unwrap();
        assert_eq!(ask["from"], 20);
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": (1..100).map(say).collect::<Vec<_>>(), "older": 0 }));
        h.settle();
        assert!(seen(&h, 20) && h.app.mat.map.line(&h.app.model.maps["p"]) == Some(20));
        // Said more: another map.
        let n = sent(&h, "ws_map").len();
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": msg("200", 200, "you", "text", "再來") }));
        h.settle();
        assert_eq!(sent(&h, "ws_map").len(), n + 1);
        // An agent was through, as another began: what came of it may be new.
        h.app.model.apply(json!({ "t": "ws_map", "panel": "p", "points": [] }));
        h.settle();
        h.app.model.chats.get_mut("p").unwrap().members[0].status_at += 5;
        h.settle();
        assert_eq!(sent(&h, "ws_map").len(), n + 2);
        // A daemon of before there was a map: said, not asked again.
        h.app.model.maps.clear();
        h.app.model.apply(json!({ "t": "error", "msg": "bad message: unknown variant `ws_map`, expected one of `x`" }));
        h.app.model.chats.get_mut("p").unwrap().members[0].status_at += 5;
        h.settle();
        assert!(h.app.model.error.is_none() && shows(&h, "背景程式還是舊版，更新後就看得到地圖") && sent(&h, "ws_map").len() == n + 2);
        h.app.model.no_maps = false;
        // One at a time, in one place.
        h.click(Role::Button, down);
        h.settle();
        assert_eq!(h.app.materials, Some(Tab::All));
        h.click(Role::Button, up);
        h.settle();
        assert_eq!(h.app.materials, Some(Tab::Map));
        h.click(Role::Button, "關閉地圖");
        h.advance(Duration::from_secs(1));
        h.settle();
        assert!(h.app.materials.is_none() && h.app.beside_materials("p", 1000.0) == 0.0);
    }

    #[test]
    fn nothing_shakes_as_the_map_opens_and_goes_somewhere() {
        let long = |i: u64| format!("第 {i} 句 {}", "很長的一段話，寬度一變就要重新換行。".repeat((i % 7 * 4) as usize));
        let all = (1..200).map(|i| { let mut m = msg(&i.to_string(), i, if i % 5 == 0 { "you" } else { "a" }, "text", &long(i)); m["turn"] = json!(i % 5 == 1); m }).collect();
        let mut h = window(all);
        let words = |h: &Harness<Window>, i: u64| h.all(Role::Label).iter().find(|e| e.name().is_some_and(|n| n.starts_with(&format!("第 {i} 句")) && !n.ends_with("止")) && e.rect().x < 690.0).map(|e| e.rect());
        // Every frame after the first change: where a line is, each place once.
        let places = |h: &mut Harness<Window>, i: u64| {
            let mut at: Vec<(i32, i32, i32)> = vec![];
            for _ in 0..40 {
                h.advance(Duration::from_millis(8));
                h.frame();
                let now = words(h, i).map_or((-1, -1, -1), |r| (r.x as i32, r.y as i32, r.w as i32));
                if at.last() != Some(&now) {
                    at.push(now);
                }
            }
            at
        };
        h.click(Role::Button, "地圖：說過的事，點了回到那裡");
        let opened = places(&mut h, 196);
        assert!(opened.len() <= 2, "its lines are broken once: {opened:?}");
        h.app.model.apply(json!({ "t": "ws_map", "panel": "p", "points": (1..40).map(|i| json!({ "id": (i * 5).to_string(), "seq": i * 5, "ts": 1, "topic": "事", "text": format!("到 {}", i * 5) })).collect::<Vec<_>>() }));
        h.settle();
        for i in [165u64, 155, 145, 190] {
            let to = h.find(Role::Label, &format!("到 {i}")).map(|e| e.rect());
            let Some(r) = to.filter(|r| (80.0..690.0).contains(&r.y)) else { panic!("{i}: {to:?}") };
            h.click_at((r.x + 4.0, r.y + 4.0));
            let went: Vec<_> = places(&mut h, i).into_iter().filter(|p| p.0 >= 0 && (-50..700).contains(&p.1)).collect();
            assert!(went.len() == 1, "{i} is put where it stays: {went:?}");
            assert!(h.app.find.jump.is_none() && h.app.mat.map.line(&h.app.model.maps["p"]) == Some(i));
            h.settle();
        }
    }

    #[test]
    fn what_was_fetched_to_be_gone_to_is_let_go_of() {
        let all = |r: std::ops::Range<u64>| r.map(|i| msg(&i.to_string(), i, "you", "text", "話")).collect::<Vec<_>>();
        let mut h = window(all(801..1001));
        h.app.model.chats.get_mut("p").unwrap().older = 800;
        h.app.materials = Some(Tab::Find);
        h.settle();
        h.app.find.jump = Some(crate::find::Jump { panel: "p".into(), id: "5".into(), seq: 5, top: false, own: false, drawn: None });
        h.settle();
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": all(1..801), "older": 0 }));
        h.settle();
        h.app.materials = None;
        h.settle();
        assert!(h.app.model.chats["p"].messages.len() == 1000 && h.app.find.jump.is_none(), "still read up there");
        h.click(Role::Button, "回到最新");
        h.settle();
        let c = &h.app.model.chats["p"];
        assert_eq!((c.messages.len(), c.older, c.messages[0].seq), (200, 800, 801));
        assert!(h.app.at.0 >= h.app.at.1 - 1.0 && h.app.kept.is_none());
    }

    #[test]
    fn a_recap_and_the_wiki_open_over_the_chat() {
        let mut h = window(vec![]);
        with_recaps(&mut h);
        h.app.acts.push(Act::Recap { panel: "p".into(), id: 1, at: Some(3) });
        h.settle();
        answer(&mut h);
        h.app.model.apply(json!({ "t": "recap_messages", "panel": "p", "id": 1, "messages": [msg("r1", 1, "you", "text", "先弄出一版？"), msg("r2", 2, "a", "text", "好，**先做聊天**。"), msg("r3", 3, "a", "tool", ""), msg("r4", 8, "you", "text", "白板呢")] }));
        h.settle();
        picture(&mut h, "know_reader");
        h.app.materials = Some(Tab::Know);
        h.app.know.chip = "decisions".into();
        h.app.recaps.reading = None;
        h.settle();
        let mut h = window(vec![]);
        with_recaps(&mut h);
        h.app.materials = Some(Tab::Know);
        h.app.know.chip = "decisions".into();
        h.settle();
        answer(&mut h);
        picture(&mut h, "know_wiki_card");
        h.click(Role::Button, "打開 Wiki");
        h.settle();
        picture(&mut h, "know_wiki");
        h.click(Role::Label, "儲存");
        h.settle();
        h.click(Role::Button, "確認有效");
        h.settle();
        assert_eq!(sent(&h, "decisions_set"), [json!({ "t": "decisions_set", "project": "s", "chat": "p", "id": "d3", "status": "in_force", "by": null })]);
    }

    #[test]
    fn knowledge_has_its_page() {
        let mut h = window(vec![]);
        h.click(Role::Label, "知識");
        h.settle();
        assert_eq!(sent(&h, "knowledge_list").len(), 1);
        answer(&mut h);
        picture(&mut h, "know_page");
        assert!(h.find(Role::Label, "丟掉的").is_none(), "what was deleted is in the trash");
        h.click(Role::Label, "發版步驟");
        h.settle();
        picture(&mut h, "know_note");
        h.click(Role::Button, "關閉詳情");
        h.settle();
        h.click(Role::Label, "訂單資料庫");
        h.settle();
        picture(&mut h, "know_item");
        h.resize(1500, 800);
        h.settle();
        picture(&mut h, "know_item_wide");
        h.resize(1100, 700);
        h.settle();
        h.click(Role::Button, "顯示");
        h.settle();
        h.app.model.apply(json!({ "t": "knowledge_secret", "id": "i1", "key": "password", "value": "hunter2" }));
        h.settle();
        assert!(h.find(Role::Label, "hunter2").is_some());
        h.click(Role::Button, "關閉詳情");
        h.settle();
        h.click(Role::Label, "訂單資料庫");
        h.settle();
        assert!(h.find(Role::Label, "hunter2").is_none(), "hidden again once it was closed");
        h.click(Role::Button, "編輯");
        h.settle();
        picture(&mut h, "know_form");
        h.click(Role::Button, "儲存");
        h.settle();
        let saved = sent(&h, "knowledge_save");
        assert_eq!((saved.len(), &saved[0]["secrets"], &saved[0]["item"]["fields"][2]["kept"]), (1, &json!({}), &json!(true)));
        h.app.model.apply(json!({ "t": "knowledge_saved", "item": saved[0]["item"] }));
        h.settle();
        assert!(h.find(Role::Button, "儲存").is_none(), "closed once it is kept");
    }

    #[test]
    fn a_recap_of_a_closed_chat_goes_back_only_on_a_yes_and_one_deleted_too() {
        let mut h = window(vec![]);
        h.app.acts.push(Act::Know("r:s/3".into()));
        h.settle();
        answer(&mut h);
        h.click(Role::Button, "還原到聊天");
        h.settle();
        assert!(sent(&h, "closed_reopen").is_empty());
        h.click(Role::Button, "還原");
        h.settle();
        assert_eq!((sent(&h, "closed_reopen")[0]["id"].as_str(), sent(&h, "recap_restore")[0]["panel"].as_str()), (Some("c9"), Some("other")));
        h.click(Role::Button, "刪除");
        h.settle();
        assert!(sent(&h, "knowledge_delete").is_empty(), "a recap goes for good");
    }

    #[test]
    fn a_memory_and_a_chats_part_of_knowledge() {
        let mut h = window(vec![]);
        h.app.acts.push(Act::Know("m:s".into()));
        h.settle();
        answer(&mut h);
        h.app.model.apply(json!({ "t": "memory", "project": "s", "lessons": [{ "id": "l1", "num": 4, "at": 1_790_000_000_000u64, "by": "claude", "when": "量 CPU 的基準", "tried": "拿改過的版本當基準", "worked": "基準要比那次改動更舊", "evidence": [24760], "events": ["e1"], "group": "判斷", "category": "量測" }], "events": [{ "id": "e1", "at": 1_790_000_000_000u64, "alias": "claude", "kind": "doubt", "text": "你沒找到 root cause", "outcome": "找到了" }], "terms": [{ "name": "推送", "aliases": ["push"] }] }));
        h.settle();
        picture(&mut h, "know_memory");
        h.click(Role::Button, "停用");
        h.settle();
        assert_eq!(sent(&h, "lesson_set")[0]["off"], "你停用的");
        let mut h = window(vec![]);
        with_recaps(&mut h);
        h.app.materials = Some(Tab::Know);
        h.settle();
        answer(&mut h);
        picture(&mut h, "know_pane");
        h.click(Role::Button, "引用");
        h.settle();
        picture(&mut h, "know_refs");
        h.click(Role::Button, "取消");
        h.settle();
        h.click(Role::Button, "取消引用");
        h.settle();
        assert_eq!(sent(&h, "knowledge_refs"), [json!({ "t": "knowledge_refs", "panel": "p", "remove": ["i1"] })]);
    }

    #[test]
    fn recaps_the_wiki_and_knowledge_are_dragged_into_the_box_too() {
        let mut h = window(vec![]);
        with_recaps(&mut h);
        h.app.materials = Some(Tab::Know);
        h.settle();
        answer(&mut h);
        let into = |h: &mut Harness<Window>, what: &str| {
            let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some(what)).map(|e| e.rect()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap_or_else(|| panic!("no {what}: {:?}", h.all(Role::Label).iter().filter_map(|e| e.name().map(String::from)).collect::<Vec<_>>()));
            h.move_to((r.x + 6.0, r.y + r.h / 2.0));
            h.settle();
            picture(h, &format!("grip-{what}"));
            h.drag_at((r.x + 6.0, r.y + r.h / 2.0), (400.0, 650.0));
            h.settle();
        };
        into(&mut h, "訂單資料庫");
        h.app.know.chip = "recap".into();
        h.settle();
        answer(&mut h);
        into(&mut h, "換成原生視窗");
        h.app.know.chip = "decisions".into();
        h.settle();
        answer(&mut h);
        // The card's head, under the chip of the same name.
        let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("Wiki")).map(|e| e.rect()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.move_to((r.x + 6.0, r.y + r.h / 2.0));
        h.settle();
        picture(&mut h, "grip-wiki");
        h.drag_at((r.x + 6.0, r.y + r.h / 2.0), (400.0, 650.0));
        h.settle();
        let refs = h.app.drafts.get("p").map(|d| d.refs.iter().map(|r| format!("{} {}", r["kind"].as_str().unwrap(), r["id"].as_str().unwrap())).collect::<Vec<_>>());
        assert_eq!(refs.unwrap_or_default(), ["knowledge i1", "recap 1", "wiki p"]);
        picture(&mut h, "quoted-knowledge");
    }

    #[test]
    fn an_agents_proposal_waits_for_a_yes() {
        let mut m = msg("k", 1, "a", "knowledge", "");
        m["change"] = json!({ "action": "update", "by": "claude", "item": "i1", "name": "訂單資料庫", "reason": "換主機了", "state": "pending", "changed": ["host"], "proposed": { "id": "i1", "kind": "conn", "name": "訂單資料庫", "fields": [{ "key": "host", "label": "主機:port", "type": "text", "value": "db2.local:5432" }], "version": 3 } });
        let mut over = msg("o", 2, "system", "knowledge", "outcome");
        over["change"] = json!({ "action": "update", "outcome": "ok", "state": "done" });
        let mut done = msg("d", 3, "a", "knowledge", "");
        done["change"] = json!({ "action": "create", "by": "claude", "item": "i2", "name": "發版步驟", "state": "done" });
        let mut h = window(vec![m, over, done]);
        answer(&mut h);
        picture(&mut h, "know_change");
        h.click(Role::Button, "同意");
        h.settle();
        assert_eq!(sent(&h, "knowledge_decide"), [json!({ "t": "knowledge_decide", "panel": "p", "msg": "k", "approve": true })]);
        h.click(Role::Button, "改一下再同意");
        h.settle();
        assert!(h.find(Role::Label, "修改 @claude 的提案後同意").is_some());
    }

    /// Another computer's window: which one it is, folders and files picked there, and what of this
    /// computer is dropped on it.
    #[test]
    fn another_computers_window() {
        let mut h = window(vec![]);
        h.app.far = Some("x1".into());
        h.app.away = Some("正在連到 x1…".into());
        h.app.model.projects.clear();
        h.advance(crate::sys::time::Duration::from_millis(300));
        assert!(h.find(Role::Label, "正在連到 x1…").is_some(), "why it isn't there yet");
        picture(&mut h, "far-first");
        h.app.away = None;
        h.app.got(json!({ "t": "state", "state": { "theme": "claude-dark", "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "cwd": "/src", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        h.app.model.chats.insert("p".into(), Default::default());
        (h.app.open, h.app.tabs) = (Some("p".into()), vec!["p".into()]);
        h.settle();

        let last = |h: &Harness<Window>, t: &str| h.app.sent.borrow().iter().rev().find(|m| m["t"] == t).cloned().unwrap_or_default();
        let answer = |h: &mut Harness<Window>, path: &str, all: Value| {
            let req = last(h, "dir_list")["req"].clone();
            h.app.got(json!({ "t": "dir_list", "req": req, "home": "/home/me", "path": path, "parent": "/home", "entries": all }));
            h.advance(crate::sys::time::Duration::from_millis(300));
            h.settle();
        };
        h.click(Role::Label, "新增專案");
        h.advance(crate::sys::time::Duration::from_millis(300));
        let asked = last(&h, "dir_list");
        assert_eq!((&asked["path"], &asked["files"]), (&json!(""), &json!(false)));
        // One that comes after another was asked for is not it.
        h.app.got(json!({ "t": "dir_list", "req": "0", "path": "/wrong", "entries": [] }));
        answer(&mut h, "/home/me", json!([{ "name": "code", "path": "/home/me/code", "is_git": false, "is_dir": true }, { "name": "site", "path": "/home/me/site", "is_git": true, "is_dir": true }]));
        picture(&mut h, "far-folders");
        h.click(Role::Label, "code");
        h.advance(Duration::from_millis(300));
        assert_eq!(last(&h, "dir_list")["path"], "/home/me/code");
        answer(&mut h, "/home/me/code", json!([]));
        h.click(Role::Button, "用這個資料夾");
        h.settle();
        assert_eq!(last(&h, "session_create"), json!({ "t": "session_create", "name": "code", "cwd": "/home/me/code", "kind": "workspace" }));

        h.click(Role::Button, "引用檔案（也可以把檔案拖進來）");
        h.advance(Duration::from_millis(300));
        let asked = last(&h, "dir_list");
        assert_eq!((&asked["path"], &asked["files"]), (&json!("/home/me/code"), &json!(true)), "where the last was picked");
        answer(&mut h, "/home/me/code", json!([{ "name": "a.pdf", "path": "/home/me/code/a.pdf", "is_dir": false }, { "name": "b.csv", "path": "/home/me/code/b.csv", "is_dir": false }]));
        h.click(Role::Label, "a.pdf");
        h.settle();
        picture(&mut h, "far-files");
        h.click(Role::Button, "引用 1 個");
        h.settle();
        assert_eq!(last(&h, "files_grant")["paths"], json!(["/home/me/code/a.pdf"]));

        let dir = crate::sys::temp_dir().join(format!("recursion-far-drop-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        crate::sys::fs::write(dir.join("x.png"), "png").unwrap();
        crate::sys::fs::write(dir.join("x.zip"), "zip").unwrap();
        let begun = Instant::now();
        h.app.take_over(cpui::Waker::new(|| {}), "p", vec![dir.join("x.png"), dir.join("x.zip")]);
        while last(&h, "image_paste").is_null() && begun.elapsed() < Duration::from_secs(5) {
            h.frame();
            crate::sys::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(last(&h, "image_paste"), json!({ "t": "image_paste", "panel": "p", "data": "cG5n", "mime": "image/png" }));
        assert!(h.app.sent.borrow().iter().all(|m| m["t"] != "files_grant" || !m.to_string().contains("x.zip")));
        crate::sys::fs::remove_dir_all(dir).unwrap();

        // The line drops: said by its mark, and with the sidebar away too.
        h.app.away = Some("跟 x1 的連線斷了，正在重連…".into());
        h.app.prefs.side_open = false;
        h.advance(Duration::from_millis(600));
        assert!(h.all(Role::Label).iter().any(|e| e.name() == Some("x1")));
        picture(&mut h, "far-dropped");
    }

    /// Settings › 遠端主機: kept for the next time, tested where it stands, and a wrong name taken for none.
    #[test]
    fn remote_hosts_page() {
        let home = crate::sys::temp_dir().join(format!("recursion-hosts-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&home).unwrap();
        crate::sys::fs::write(home.join("remotes.json"), r#"["-bad"]"#).unwrap();
        let mut h = window(vec![]);
        h.app.home = home.clone();
        h.app.acts.push(Act::Settings(Page::Remote));
        h.frame();
        h.advance(Duration::from_millis(300));
        assert!(h.find(Role::Label, "-bad").is_some());
        h.click(Role::Button, "測試連線");
        let begun = Instant::now();
        while h.find(Role::Label, "這不是主機的名字").is_none() && begun.elapsed() < Duration::from_secs(5) {
            h.frame();
            crate::sys::thread::sleep(Duration::from_millis(5));
        }
        assert!(h.find(Role::Label, "這不是主機的名字").is_some());
        h.click(Role::TextInput, "主機");
        h.type_text("me@x1");
        h.click(Role::Button, "新增");
        h.settle();
        assert_eq!(crate::remote::saved(&home), ["-bad", "me@x1"]);
        picture(&mut h, "hosts");
        drop(h);
        crate::sys::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn up_brings_back_what_was_sent() {
        let mut h = window(vec![msg("1", 1, "you", "text", "first"), msg("2", 2, "a", "text", "an answer"), msg("3", 3, "you", "text", "two\nlines"), msg("4", 4, "you", "text", "last")]);
        h.settle();
        let press = |h: &mut Harness<Window>, k: Key, want: &str| {
            h.key(k);
            h.settle();
            assert_eq!(h.app.drafts["p"].text, want, "{k:?}");
        };
        press(&mut h, Key::Up, "last");
        press(&mut h, Key::Up, "two\nlines");
        // Through its lines first.
        press(&mut h, Key::Up, "two\nlines");
        press(&mut h, Key::Up, "first");
        press(&mut h, Key::Up, "first");
        press(&mut h, Key::Down, "two\nlines");
        press(&mut h, Key::Down, "last");
        press(&mut h, Key::Down, "");
        // Something written stays.
        h.type_text("draft");
        press(&mut h, Key::Up, "draft");
        h.app.drafts.get_mut("p").unwrap().text.clear();
        h.settle();
        press(&mut h, Key::Up, "last");
        h.type_text("!");
        press(&mut h, Key::Up, "last!");
    }
}
