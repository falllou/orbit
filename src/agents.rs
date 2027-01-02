//! What coding agents are doing: running, waiting for an answer, done.
//!
//! Agents tell it themselves, through the hooks they document, which run
//! `orbit.exe --agent-event …` (see `scripts`). Off until the user connects Claude Code, which
//! `connect` writes in its settings, or pastes `setup` in those of another agent.
//!
//! Claude Code also asks here before it runs a tool. Only a click on what the island shows whole
//! allows it: anything else, such as an island that closes, decides nothing and leaves the
//! question to the window of the agent. When it asks the user to choose, the answers are buttons: a
//! choice allows nothing by itself.

use crate::json::{Json, object, parse_json};
use crate::net::encode;
use crate::scripts::clean;
use std::ffi::OsString;
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_AGENTS: usize = 12;
const MAX_MESSAGE: usize = 200;
const MAX_ID: usize = 64;
const MAX_NAME: usize = 24;
const MAX_FOLDER: usize = 1024;
/// The agent of the sessions that `claude_app` reads. Their `folder` is their title.
pub const CLOUD: &str = "claude-cloud";
/// Readings that must agree before a session of the cloud is said to be over: the app is late to
/// tell what it shows.
const AGREE: u8 = 2;
/// Characters of an answer. The link that opens a discussion allows 5,000.
const MAX_PROMPT: usize = 5000;
/// Steps kept for each agent: those the island shows.
pub const STEPS: usize = 4;
const MAX_STEP: usize = 120;
/// Room for a question. A larger one is only shown in part, and cannot be allowed from here.
pub const COLUMNS: usize = 58;
pub const LINES: usize = 12;
/// One more character than fits, which tells that something is missing.
const MAX_ASK: usize = COLUMNS * LINES + 1;
const MAX_ASKS: usize = 8;
/// The tool with which Claude Code lets the user choose between answers.
const CHOICES: &str = "AskUserQuestion";
/// Of its input, in bytes: what the local address takes, less the rest of the event.
const MAX_CHOICES: usize = 12 << 10;
/// Height of a line of a question, and of what an answer means.
pub const ASK_H: f32 = 18.0;
pub const HINT_H: f32 = 15.0;
/// Around the texts of an answer, and after it.
pub const PAD: f32 = 5.0;
pub const GAP: f32 = 5.0;
/// What a question and its answers may take in the island, under the name of the project.
const ROOM: f32 = 284.0;
/// How long a question waits for a click. Claude Code gives the hook a little more.
pub const ASK_TIME: Duration = Duration::from_secs(290);
/// A click so soon after the questions changed was meant for what was there before.
const TOO_SOON: Duration = Duration::from_millis(700);
/// HTTP statuses that carry the answer of the user.
pub const ALLOWED: u16 = 202;
pub const DENIED: u16 = 409;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Running,
    /// For an answer or a permission.
    Waiting,
    Done,
    Failed,
}

impl State {
    pub fn label(self, french: bool) -> &'static str {
        match (self, french) {
            (State::Running, true) => "En cours",
            (State::Running, false) => "Running",
            (State::Waiting, true) => "Attend une réponse",
            (State::Waiting, false) => "Needs an answer",
            (State::Done, true) => "Terminé",
            (State::Done, false) => "Done",
            (State::Failed, true) => "Arrêté par une erreur",
            (State::Failed, false) => "Stopped by an error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    State(State),
    /// Tools ran: whatever was asked got its answer.
    Resumed,
    /// The session is closed.
    Ended,
    /// It is about to use a tool.
    Step,
    /// It wants to use one, and the user has to agree.
    Ask,
}

const KINDS: [(&str, Kind); 8] = [
    ("running", Kind::State(State::Running)),
    ("waiting", Kind::State(State::Waiting)),
    ("done", Kind::State(State::Done)),
    ("failed", Kind::State(State::Failed)),
    ("resumed", Kind::Resumed),
    ("end", Kind::Ended),
    ("step", Kind::Step),
    ("ask", Kind::Ask),
];

/// What an agent does with a tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub tool: String,
    /// The file, the command: one line. For `Kind::Ask`, all of it, as it is.
    pub text: String,
    /// First line that an edit changes, before and after.
    pub removed: String,
    pub added: String,
}

impl Step {
    fn new(tool: &str, input: &Json) -> Step {
        let text = |key| input.str(key).unwrap_or_default();
        let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        let shown = match tool {
            "Read" | "Edit" | "Write" => file(text("file_path")),
            "NotebookEdit" => file(text("notebook_path")),
            "Bash" | "PowerShell" => text("command").into(),
            "Grep" | "Glob" => text("pattern").into(),
            "WebFetch" => text("url").into(),
            "WebSearch" => text("query").into(),
            "Agent" | "Task" => text("description").into(),
            _ => String::new(),
        };
        let (mut old, mut new) = (text("old_string").lines(), text("new_string").lines());
        let (removed, added) = loop {
            match (old.next(), new.next()) {
                (Some(a), Some(b)) if a == b => {}
                (a, b) => break (a.unwrap_or_default(), b.unwrap_or_default()),
            }
        };
        Step {
            tool: clean(tool, MAX_ID),
            text: clean(&shown, MAX_STEP),
            removed: clean(removed, MAX_STEP),
            added: clean(added, MAX_STEP),
        }
    }

    /// What it asks to do, in full: a field we do not know is never left out.
    fn asked(tool: &str, input: &Json) -> Step {
        let text = |key| input.str(key).unwrap_or_default();
        let only = |known: &[&str]| match input {
            Json::Object(fields) => fields.iter().all(|(key, _)| known.contains(&&key[..])),
            _ => false,
        };
        let signed = |sign: &str, text: &str| -> String {
            text.lines().map(|l| format!("\n{sign} {l}")).collect()
        };
        let edit = ["file_path", "old_string", "new_string"];
        let shown = match tool {
            "Bash" | "PowerShell"
                if only(&["command", "description", "timeout", "run_in_background"]) =>
            {
                text("command").into()
            }
            "Edit"
                if only(&edit)
                    || only(&[&edit[..], &["replace_all"]].concat())
                        && input.bool("replace_all") == Some(false) =>
            {
                let (old, new) = (text("old_string"), text("new_string"));
                format!(
                    "{}{}{}",
                    text("file_path"),
                    signed("-", old),
                    signed("+", new)
                )
            }
            "Write" if only(&["file_path", "content"]) => {
                format!("{}{}", text("file_path"), signed("+", text("content")))
            }
            "Read" if only(&["file_path"]) => text("file_path").into(),
            "WebFetch" if only(&["url", "prompt"]) => text("url").into(),
            _ => input.to_string(),
        };
        Step {
            tool: clean(tool, MAX_ID),
            text: shown.chars().take(MAX_ASK).collect(),
            ..Default::default()
        }
    }

    /// Which of `PHASES` it belongs to: whatever is neither reading nor writing runs something.
    fn phase(&self) -> usize {
        match self.tool.as_str() {
            "Read" | "Grep" | "Glob" | "WebFetch" | "WebSearch" => 0,
            "Edit" | "Write" | "NotebookEdit" => 1,
            _ => 2,
        }
    }

    /// In words, for the tools whose name says little.
    pub fn label(&self, french: bool) -> &str {
        let words = match self.tool.as_str() {
            "Read" => ("Lit", "Reads"),
            "Edit" | "NotebookEdit" => ("Modifie", "Edits"),
            "Write" => ("Écrit", "Writes"),
            "Bash" | "PowerShell" => ("Exécute", "Runs"),
            "Grep" | "Glob" => ("Cherche", "Searches"),
            "WebFetch" | "WebSearch" => ("Sur le web", "On the web"),
            "Agent" | "Task" => ("Délègue", "Delegates"),
            CHOICES => ("Pose une question", "Asks"),
            // Those of a connector are called mcp__server__tool.
            other => return other.rsplit("__").next().unwrap_or(other),
        };
        if french { words.0 } else { words.1 }
    }
}

/// Cuts a question in lines of `COLUMNS`, for letters that all have one width. False when they
/// are not all of it, or when a character could hide or change what the user reads.
fn fold(text: &str) -> (Vec<String>, bool) {
    let mut whole = text.chars().count() < MAX_ASK;
    let mut lines = vec![];
    let text = text.replace("\r\n", "\n").replace('\t', "    ");
    for line in text.trim_end_matches('\n').split('\n') {
        let mut plain = line.chars().map(|c| {
            let known = matches!(c, ' '..='~' | '¡'..='ſ' | '‐'..='…' | '€') && c != '\u{ad}';
            whole &= known;
            if known { c } else { '?' }
        });
        loop {
            let part: String = plain.by_ref().take(COLUMNS).collect();
            if part.is_empty() && !line.is_empty() {
                break;
            }
            lines.push(part);
            if line.is_empty() {
                break;
            }
        }
    }
    if lines.len() > LINES {
        whole = false;
        lines.truncate(LINES - 1);
        lines.push("…".into());
    }
    (lines, whole)
}

/// The widest a letter can be in Geist, for a size of 1. Others come from a font of Windows.
fn width(c: char) -> f32 {
    match c {
        ' ' => 0.25,
        'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|'
        | '(' | ')' | '-' | '’' | '“' | '”' => 0.44,
        'm' | 'w' | 'M' | 'W' | '@' | '%' | '—' | 'œ' | 'Œ' | 'æ' | 'Æ' => 1.11,
        'a' | 'c' | 's' | 'y' | 'z' | 'à'..='å' | 'ç' => 0.58,
        '0' => 0.69,
        'a'..='z' | '1'..='9' | 'ß'..='ÿ' => 0.66,
        ' '..='~' | '¡'..='ſ' | '…' | '€' | '→' => 0.83,
        _ => 1.4,
    }
}

/// Cuts a text between its words in lines no wider than `room`, for letters of this size.
fn wrap(text: &str, size: f32, room: f32) -> Vec<String> {
    let wide = |s: &str| s.chars().map(width).sum::<f32>() * size;
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = &lines[lines.len() - 1];
        if !line.is_empty() {
            if wide(line) + wide(" ") + wide(word) <= room {
                *lines.last_mut().unwrap() += " ";
            } else {
                lines.push(String::new());
            }
        }
        for c in word.chars() {
            // A word alone can be too long, such as a path.
            if wide(&lines[lines.len() - 1]) + width(c) * size > room {
                lines.push(String::new());
            }
            lines.last_mut().unwrap().push(c);
        }
    }
    lines
}

/// One of the questions of `CHOICES`, as the island shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub lines: Vec<String>,
    pub answers: Vec<Answer>,
    /// More than one answer can be chosen.
    pub many: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub label: Vec<String>,
    /// What it means. Cut, with a sign that tells it, when there is no room for all of it.
    pub hint: Vec<String>,
}

impl Answer {
    pub fn height(&self) -> f32 {
        2.0 * PAD + self.label.len() as f32 * ASK_H + self.hint.len() as f32 * HINT_H
    }
}

impl Choice {
    /// Every question of this input. `None` when the island cannot show one of them, or all that
    /// it needs to be understood: only the window of the agent can answer then.
    pub fn read(input: &Json) -> Option<Vec<Choice>> {
        let questions = input.list("questions");
        let texts = |list: &[Json], key| -> Option<Vec<String>> {
            let all = list.iter().map(|one| one.str(key).map(String::from));
            let all: Vec<_> = all.collect::<Option<_>>()?;
            // The answer is told by its text: twice the same one would say nothing.
            let twice = (1..all.len()).any(|i| all[..i].contains(&all[i]));
            (!twice).then_some(all)
        };
        texts(questions, "question")?;
        let one = |q: &Json| {
            texts(q.list("options"), "label")?;
            Choice::one(q)
        };
        let all: Vec<_> = questions.iter().map(one).collect::<Option<_>>()?;
        (1..=4).contains(&all.len()).then_some(all)
    }

    fn one(question: &Json) -> Option<Choice> {
        // A preview, for one, is not shown here.
        let only = |json: &Json, known: &[&str]| match json {
            Json::Object(fields) => fields.iter().all(|(key, _)| known.contains(&&key[..])),
            _ => false,
        };
        // Whole, and with nothing that hides or changes what the user reads.
        let whole = |text: &str| {
            let shown = clean(text, MAX_ASK);
            let same = shown.split(' ').eq(text.split_whitespace());
            (same && !shown.is_empty()).then_some(shown)
        };
        let options = question.list("options");
        if !only(question, &["question", "header", "options", "multiSelect"])
            || !(2..=6).contains(&options.len())
        {
            return None;
        }
        let many = question.bool("multiSelect") == Some(true);
        // Beside its box to tick.
        let room = if many { 384.0 } else { 408.0 };
        let answer = |option: &Json| {
            if !only(option, &["label", "description"]) {
                return None;
            }
            let hint = clean(option.str("description").unwrap_or_default(), MAX_ASK);
            Some(Answer {
                label: wrap(&whole(option.str("label")?)?, 13.0, room),
                hint: match &hint[..] {
                    "" => vec![],
                    hint => wrap(hint, 11.5, room),
                },
            })
        };
        let mut choice = Choice {
            lines: wrap(&whole(question.str("question")?)?, 13.5, 430.0),
            answers: options.iter().map(answer).collect::<Option<_>>()?,
            many,
        };
        // The longest meanings give way first.
        while choice.height() > ROOM {
            let longest = choice.answers.iter_mut().max_by_key(|a| a.hint.len())?;
            if longest.hint.len() < 2 {
                return None;
            }
            longest.hint.pop();
            let last = longest.hint.last_mut()?;
            if !last.ends_with('…') {
                // In the place of the last letter, so that it fits.
                last.pop();
                last.push('…');
            }
        }
        Some(choice)
    }

    /// Of the question and of its answers.
    pub fn height(&self) -> f32 {
        let answers = self.answers.iter().map(|a| a.height() + GAP);
        self.lines.len() as f32 * ASK_H + GAP + answers.sum::<f32>()
    }
}

/// The input of `CHOICES` with what the user chose, as Claude Code wants it: the numbers of the
/// answers to each question, in `picks`.
pub fn chosen(input: &Json, picks: &Json) -> Option<Json> {
    let (Json::Object(fields), Json::Array(picks)) = (input, picks) else {
        return None;
    };
    let questions = input.list("questions");
    if questions.is_empty() || picks.len() != questions.len() {
        return None;
    }
    let mut answers = vec![];
    for (question, picks) in questions.iter().zip(picks) {
        let Json::Array(picks) = picks else {
            return None;
        };
        let label = |pick: &Json| match pick {
            Json::Number(i) => question.list("options").get(*i as usize)?.str("label"),
            _ => None,
        };
        let labels: Vec<_> = picks.iter().map(label).collect::<Option<_>>()?;
        if labels.is_empty() {
            return None;
        }
        let text = question.str("question")?;
        answers.push((text.to_string(), labels.join(", ")[..].into()));
    }
    let mut fields = fields.clone();
    fields.retain(|(key, _)| key != "answers");
    fields.push(("answers".into(), Json::Object(answers)));
    Some(Json::Object(fields))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    agent: String,
    id: String,
    folder: String,
    kind: Kind,
    message: String,
    /// Of `Kind::Step` and `Kind::Ask`, and only of them.
    step: Option<Step>,
    /// What `CHOICES` was given, when the island can show it.
    pub input: Option<Json>,
}

impl Event {
    fn new(agent: &str, id: &str, folder: &str, kind: Kind, message: &str) -> Option<Event> {
        let agent = clean(agent, MAX_NAME);
        // Not cleaned: a changed path is another folder.
        let fits = folder.len() <= MAX_FOLDER && !folder.chars().any(char::is_control);
        (!agent.is_empty()).then(|| Event {
            agent,
            id: clean(id, MAX_ID),
            folder: if fits { folder.into() } else { String::new() },
            kind,
            message: clean(message, MAX_MESSAGE),
            step: None,
            input: None,
        })
    }

    /// The agent waits for `Agents::answer`.
    pub fn asks(&self) -> bool {
        self.kind == Kind::Ask
    }

    /// For any agent whose script calls `--agent-event <name> --state <state>`.
    pub fn from_state(
        agent: &str,
        state: &str,
        id: Option<&str>,
        folder: Option<&str>,
        message: Option<&str>,
    ) -> Option<Event> {
        let kind = KINDS.iter().find(|(name, _)| *name == state)?.1;
        if matches!(kind, Kind::Step | Kind::Ask) {
            return None;
        }
        let or_empty = Option::unwrap_or_default;
        Event::new(
            agent,
            or_empty(id),
            or_empty(folder),
            kind,
            or_empty(message),
        )
    }

    /// The JSON of a Claude Code or Codex hook, which have the same fields, or of Codex's
    /// `notify`. `None` for what changes nothing here.
    pub fn from_hook(agent: &str, json: &Json) -> Option<Event> {
        let text = |key| json.str(key).unwrap_or_default();
        if text("type") == "agent-turn-complete" {
            let (id, message) = (text("thread-id"), text("last-assistant-message"));
            return Event::new(agent, id, text("cwd"), Kind::State(State::Done), message);
        }
        match agent {
            "antigravity" => return antigravity(json),
            "hermes" => return hermes(json),
            _ => {}
        }
        let tool = text("tool_name");
        let input = json.get("tool_input").unwrap_or(&Json::Null);
        if (text("hook_event_name"), agent, tool) == ("PermissionRequest", "claude", CHOICES)
            && input.to_string().len() <= MAX_CHOICES
            && let Some(event) = Event::choices(agent, text("session_id"), text("cwd"), input)
        {
            return Some(event);
        }
        let step = match text("hook_event_name") {
            "PreToolUse" => Some((Kind::Step, Step::new(tool, input))),
            // These two want more than a yes. Only Claude Code reads the answer we give.
            "PermissionRequest"
                if agent == "claude" && ![CHOICES, "ExitPlanMode"].contains(&tool) =>
            {
                Some((Kind::Ask, Step::asked(tool, input)))
            }
            _ => None,
        };
        if let Some((kind, step)) = step {
            let event = Event::new(agent, text("session_id"), text("cwd"), kind, "")?;
            let step = Some(step);
            return Some(Event { step, ..event });
        }
        let (state, message) = match text("hook_event_name") {
            "UserPromptSubmit" => (State::Running, text("prompt")),
            "PermissionRequest" => (State::Waiting, tool),
            "Notification" => match text("notification_type") {
                "permission_prompt"
                | "elicitation_dialog"
                | "elicitation_url_dialog"
                | "agent_needs_input" => (State::Waiting, text("message")),
                _ => return None,
            },
            "Stop" => (State::Done, text("last_assistant_message")),
            "StopFailure" => (State::Failed, text("last_assistant_message")),
            "Interrupt" => (State::Done, ""),
            name => {
                let kind = match name {
                    "PostToolBatch" | "PostToolUse" => Kind::Resumed,
                    "SessionEnd" => Kind::Ended,
                    _ => return None,
                };
                return Event::new(agent, text("session_id"), text("cwd"), kind, "");
            }
        };
        let (id, folder) = (text("session_id"), text("cwd"));
        Event::new(agent, id, folder, Kind::State(state), message)
    }

    /// The user has to choose between answers.
    fn choices(agent: &str, id: &str, folder: &str, input: &Json) -> Option<Event> {
        Choice::read(input)?;
        let first = input.list("questions").first()?.str("question")?;
        let step = Some(Step {
            tool: CHOICES.into(),
            text: clean(first, MAX_MESSAGE),
            ..Default::default()
        });
        let event = Event::new(agent, id, folder, Kind::Ask, "")?;
        let input = Some(input.clone());
        Some(Event {
            step,
            input,
            ..event
        })
    }

    pub fn to_json(&self) -> Json {
        let kind = KINDS.iter().find(|(_, k)| *k == self.kind);
        let step = self.step.as_ref().map_or(Json::Null, |s| {
            object([
                ("tool", s.tool[..].into()),
                ("text", s.text[..].into()),
                ("removed", s.removed[..].into()),
                ("added", s.added[..].into()),
            ])
        });
        object([
            ("step", step),
            ("input", self.input.clone().unwrap_or(Json::Null)),
            ("agent", self.agent[..].into()),
            ("id", self.id[..].into()),
            ("folder", self.folder[..].into()),
            ("state", kind.map_or("", |k| k.0).into()),
            ("message", self.message[..].into()),
        ])
    }

    pub fn from_json(json: &Json) -> Option<Event> {
        let (id, folder, message) = (json.str("id"), json.str("folder"), json.str("message"));
        let (agent, state) = (json.str("agent")?, json.str("state")?);
        let kind = match state {
            "step" => Kind::Step,
            "ask" => Kind::Ask,
            _ => return Event::from_state(agent, state, id, folder, message),
        };
        if let Some(input @ Json::Object(_)) = json.get("input") {
            let (id, folder) = (id.unwrap_or_default(), folder.unwrap_or_default());
            return Event::choices(agent, id, folder, input);
        }
        let step = json.get("step")?;
        let text = |key| step.str(key).unwrap_or_default();
        let line = |key| clean(text(key), MAX_STEP);
        let step = Some(Step {
            tool: clean(step.str("tool")?, MAX_ID),
            text: match kind {
                Kind::Ask => text("text").chars().take(MAX_ASK).collect(),
                _ => line("text"),
            },
            removed: line("removed"),
            added: line("added"),
        });
        let (id, folder) = (id.unwrap_or_default(), folder.unwrap_or_default());
        let event = Event::new(agent, id, folder, kind, "")?;
        Some(Event { step, ..event })
    }
}

/// A hook of Google Antigravity. None of them tells that it waits for a permission, nor that the
/// conversation is closed.
fn antigravity(json: &Json) -> Option<Event> {
    let text = |key| json.str(key).unwrap_or_default();
    let id = text("conversationId");
    // A helper that ends does not end the conversation.
    if json
        .str("rootConversationId")
        .is_some_and(|root| root != id)
    {
        return None;
    }
    let (state, message) = match text("hookEventName") {
        "PreInvocation" => (State::Running, text("lastUserInput")),
        "Stop" if text("terminationReason") == "ERROR" => (State::Failed, text("error")),
        "Stop" => (State::Done, ""),
        _ => return None,
    };
    Event::new("antigravity", id, text("cwd"), Kind::State(state), message)
}

/// A shell hook of Hermes, the agent of Nous Research.
fn hermes(json: &Json) -> Option<Event> {
    let text = |key| json.str(key).unwrap_or_default();
    let extra = json.get("extra").unwrap_or(&Json::Null);
    let more = |key| extra.str(key).unwrap_or_default();
    // A helper has a session of its own, which nothing closes.
    if more("platform") == "subagent" {
        return None;
    }
    let id = text("session_id");
    let (kind, message) = match text("hook_event_name") {
        "pre_llm_call" => (Kind::State(State::Running), more("user_message")),
        "pre_approval_request" => (Kind::State(State::Waiting), more("description")),
        // Some versions do not say which session asks: the question is then a line of its own.
        "post_approval_response" if id.is_empty() => (Kind::Ended, ""),
        "post_approval_response" => (Kind::Resumed, ""),
        // After each turn, despite its name.
        "on_session_end" if extra.bool("failed") == Some(true) => (Kind::State(State::Failed), ""),
        "on_session_end" => (Kind::State(State::Done), ""),
        "on_session_finalize" => (Kind::Ended, ""),
        _ => return None,
    };
    Event::new("hermes", id, text("cwd"), kind, message)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    /// As given on the command line: "claude", "codex", or any other.
    pub agent: String,
    pub id: String,
    pub folder: String,
    pub state: State,
    /// The prompt while it runs, then the question or the answer. May be empty.
    pub message: String,
    /// Its window may still be there.
    pub open: bool,
    /// Beginning of this state.
    pub since: Instant,
    /// Since the last prompt, the last one now.
    pub steps: Vec<Step>,
    /// Which `PHASES` this turn went through: `steps` forgets the oldest ones.
    pub did: [bool; 3],
}

/// What a turn goes through, in French and in English.
const PHASES: [(&str, &str); 3] = [("Lit", "Read"), ("Modifie", "Edit"), ("Exécute", "Run")];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Reached,
    /// Of this state: what it does or waits for now, or how it ended.
    Now(State),
    Ahead,
}

impl Agent {
    pub fn name(&self) -> &str {
        match self.agent.as_str() {
            "claude" => "Claude Code",
            CLOUD => "Claude cloud",
            "codex" => "Codex",
            "antigravity" => "Antigravity",
            "hermes" => "Hermes",
            other => other,
        }
    }

    /// The progress of the turn, its end last.
    pub fn progress(&self, french: bool) -> Vec<(&'static str, Mark)> {
        let say = |(fr, en): (&'static str, &'static str)| if french { fr } else { en };
        let over = matches!(self.state, State::Done | State::Failed);
        let now = self.steps.last().map(Step::phase).filter(|_| !over);
        let mut all = vec![];
        if self.did.contains(&true) {
            all.extend(PHASES.into_iter().enumerate().map(|(i, name)| {
                let mark = match (now == Some(i), self.did[i]) {
                    (true, _) => Mark::Now(self.state),
                    (_, true) => Mark::Reached,
                    _ => Mark::Ahead,
                };
                (say(name), mark)
            }));
        } else if !over {
            // Some agents never tell their steps.
            let name = match self.state {
                State::Waiting => ("Attend", "Waits"),
                _ => ("Réfléchit", "Thinks"),
            };
            all.push((say(name), Mark::Now(self.state)));
        }
        all.push(match self.state {
            State::Done => (say(("Terminé", "Done")), Mark::Reached),
            State::Failed => (say(("Arrêté", "Stopped")), Mark::Now(State::Failed)),
            _ => (say(("Terminé", "Done")), Mark::Ahead),
        });
        all
    }

    /// Last part of the path, or the title of a session of the cloud.
    pub fn folder_name(&self) -> &str {
        if self.agent == CLOUD {
            return &self.folder;
        }
        let path = self.folder.trim_end_matches(['/', '\\']);
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }
}

/// A tool that an agent may only use if the user agrees.
pub struct Question {
    pub number: u64,
    pub agent: String,
    pub id: String,
    pub tool: Step,
    /// What is asked, as the island shows it.
    pub lines: Vec<String>,
    /// These lines are all of it. Otherwise, it can only be refused from here.
    pub whole: bool,
    /// What the user has to choose instead: nothing is then allowed nor refused.
    pub choices: Vec<Choice>,
    /// The answers chosen so far, for each of them.
    pub picks: Vec<Vec<usize>>,
    /// The one that is shown.
    pub at: usize,
    /// Its hook waits at the other end.
    hook: TcpStream,
}

impl Drop for Question {
    /// Without an answer before, the hook hears that nothing was decided.
    fn drop(&mut self) {
        let _ = self.hook.shutdown(Shutdown::Both);
    }
}

/// A click on one of the `choices` of a question.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Answer(usize),
    /// The answers are chosen, when there can be many.
    Next,
    Back,
}

#[derive(Default)]
pub struct Agents {
    /// Newest change first.
    list: Vec<Agent>,
    /// Oldest first.
    questions: Vec<Question>,
    /// Number of the last question.
    last: u64,
    /// Last time `questions` changed.
    changed: Option<Instant>,
    /// Last time an agent said something.
    heard: Option<Instant>,
    /// Sessions of the cloud that seem to be over, and for how many readings.
    quiet: Vec<(String, u8)>,
}

impl Agents {
    pub fn list(&self) -> &[Agent] {
        &self.list
    }

    pub fn heard(&self) -> Option<Instant> {
        self.heard
    }

    /// The sessions that wait for the user first, the oldest question before the others: a new one
    /// does not take the place of the one being read.
    pub fn in_order(&self) -> Vec<&Agent> {
        let mut all: Vec<_> = self.list.iter().collect();
        all.sort_by_key(|a| match self.question(&a.agent, &a.id) {
            Some(q) => q.number,
            None => u64::MAX - u64::from(a.state == State::Waiting),
        });
        all
    }

    /// The oldest one of this session.
    pub fn question(&self, agent: &str, id: &str) -> Option<&Question> {
        let mut all = self.questions.iter();
        all.find(|q| q.agent == agent && q.id == id)
    }

    /// What the closed island says of this one. It may cut the end: what matters comes first.
    pub fn news(&self, a: &Agent, french: bool) -> String {
        let label = a.state.label(french);
        if a.agent == CLOUD {
            return format!("Claude : {label} · {}", a.folder_name());
        }
        let asked = self.question(&a.agent, &a.id).map(|q| &q.tool);
        let text = match asked.filter(|tool| tool.tool == CHOICES) {
            Some(tool) => &tool.text,
            // One that only its window can show: the event had no more than the name of the tool.
            None if a.state == State::Waiting && a.message == CHOICES => a.folder_name(),
            None => return format!("{} : {label}", a.name()),
        };
        let asks = if french {
            "Question de Claude"
        } else {
            "Claude asks"
        };
        format!("{asks} : {text}")
    }

    /// The same, for a session of Claude that began to wait for the user a moment ago.
    pub fn claude_asks(&self, french: bool) -> Option<String> {
        let waits = |a: &&Agent| {
            [CLOUD, "claude"].contains(&&*a.agent)
                && a.state == State::Waiting
                && a.since.elapsed() < Duration::from_secs(10)
        };
        Some(self.news(self.list.iter().find(waits)?, french))
    }

    /// Number of the newest one.
    pub fn newest(&self) -> Option<u64> {
        self.questions.last().map(|q| q.number)
    }

    /// An agent that was killed says nothing: the user removes it.
    pub fn remove(&mut self, agent: &str, id: &str) {
        self.list.retain(|a| a.agent != agent || a.id != id);
        self.settle(agent, id, Instant::now());
    }

    /// The questions of this session were answered elsewhere, or no longer matter.
    fn settle(&mut self, agent: &str, id: &str, now: Instant) {
        let before = self.questions.len();
        self.questions.retain(|q| q.agent != agent || q.id != id);
        if self.questions.len() != before {
            self.changed = Some(now);
        }
    }

    /// Shows the question of an event that `asks`. Its hook waits at the end of `hook`. Returns
    /// its number, or `None` when the hook must not wait.
    pub fn ask(&mut self, event: Event, hook: TcpStream, now: Instant) -> Option<u64> {
        let (agent, id, tool) = (event.agent.clone(), event.id.clone(), event.step.clone()?);
        let choices = event.input.as_ref().and_then(Choice::read);
        let choices = choices.unwrap_or_default();
        self.apply(event, now);
        if self.questions.len() >= MAX_ASKS {
            return None;
        }
        let (lines, whole) = fold(&tool.text);
        self.last += 1;
        self.changed = Some(now);
        self.questions.push(Question {
            number: self.last,
            agent,
            id,
            whole: whole && !tool.text.trim().is_empty() && choices.is_empty(),
            picks: vec![vec![]; choices.len()],
            choices,
            at: 0,
            tool,
            lines,
            hook,
        });
        Some(self.last)
    }

    /// The click of the user. Does nothing when it cannot have been meant for this question.
    pub fn answer(&mut self, number: u64, allow: bool, now: Instant) {
        let Some(i) = self.questions.iter().position(|q| q.number == number) else {
            return;
        };
        let soon = self.changed.is_some_and(|t| now < t + TOO_SOON);
        if allow && (soon || !self.questions[i].whole) {
            return;
        }
        let status = if allow { ALLOWED } else { DENIED };
        let _ = crate::scripts::respond(&mut self.questions[i].hook, status, "");
        self.close(number, true, now);
    }

    /// The same for a question with `choices`. The last one sends the answers.
    pub fn pick(&mut self, number: u64, pick: Pick, now: Instant) {
        let soon = self.changed.is_some_and(|t| now < t + TOO_SOON);
        let Some(q) = self.questions.iter_mut().find(|q| q.number == number) else {
            return;
        };
        let Some(choice) = q.choices.get(q.at).filter(|_| !soon) else {
            return;
        };
        let picks = &mut q.picks[q.at];
        match pick {
            Pick::Answer(i) if i >= choice.answers.len() => return,
            Pick::Answer(i) if choice.many => {
                match picks.iter().position(|p| *p == i) {
                    Some(at) => drop(picks.remove(at)),
                    None => picks.push(i),
                }
                picks.sort();
                return;
            }
            Pick::Answer(i) => *picks = vec![i],
            Pick::Next if picks.is_empty() => return,
            Pick::Next => {}
            Pick::Back => {
                q.at = q.at.saturating_sub(1);
                self.changed = Some(now);
                return;
            }
        }
        self.changed = Some(now);
        if q.at + 1 < q.choices.len() {
            q.at += 1;
            return;
        }
        let numbers = |picks: &Vec<usize>| {
            Json::Array(picks.iter().map(|i| Json::Number(*i as f64)).collect())
        };
        let body = Json::Array(q.picks.iter().map(numbers).collect()).to_string();
        let _ = crate::scripts::respond(&mut q.hook, ALLOWED, &body);
        self.close(number, true, now);
    }

    /// The hook waits no more. `answered`: here or in the window of the agent, which goes on.
    pub fn close(&mut self, number: u64, answered: bool, now: Instant) {
        let Some(i) = self.questions.iter().position(|q| q.number == number) else {
            return;
        };
        let q = self.questions.remove(i);
        self.changed = Some(now);
        if answered && self.question(&q.agent, &q.id).is_none() {
            let mut all = self.list.iter_mut();
            if let Some(a) = all.find(|a| a.agent == q.agent && a.id == q.id)
                && a.state == State::Waiting
            {
                (a.state, a.since) = (State::Running, now);
            }
        }
    }

    /// `seen` is all that the app shows now. True when something changed.
    pub fn follow_cloud(&mut self, seen: &[crate::claude_app::Session], now: Instant) -> bool {
        let mut events = vec![];
        for s in seen {
            let Some(state) = s.state else {
                continue;
            };
            let known = self.list.iter().find(|a| a.agent == CLOUD && a.id == s.id);
            // How it runs says nothing more than the state.
            let says = if state == State::Running { "" } else { &s.says };
            if known.is_none_or(|a| (a.state, &*a.message, &a.folder) != (state, says, &s.title)) {
                events.extend(Event::new(CLOUD, &s.id, &s.title, Kind::State(state), says));
            }
        }
        let mut quiet = vec![];
        let active =
            |a: &&Agent| a.agent == CLOUD && matches!(a.state, State::Running | State::Waiting);
        for a in self.list.iter().filter(active) {
            let now = seen.iter().find(|s| s.id == a.id);
            if now.is_some_and(|s| s.state.is_some()) {
                continue;
            }
            let times = self.quiet.iter().find(|q| q.0 == a.id).map_or(0, |q| q.1) + 1;
            if times < AGREE {
                quiet.push((a.id.clone(), times));
                continue;
            }
            // One that is no longer shown is only forgotten: how it goes on is not known.
            let kind = now.map_or(Kind::Ended, |_| Kind::State(State::Done));
            events.extend(Event::new(CLOUD, &a.id, &a.folder, kind, ""));
        }
        self.quiet = quiet;
        let changed = !events.is_empty();
        for event in events {
            self.apply(event, now);
        }
        changed
    }

    /// The user no longer follows the cloud.
    pub fn forget_cloud(&mut self) {
        self.list.retain(|a| a.agent != CLOUD);
    }

    pub fn apply(&mut self, event: Event, now: Instant) {
        self.heard = Some(now);
        let same = |a: &Agent| a.agent == event.agent && a.id == event.id;
        let known = self.list.iter().position(same);
        let (state, message) = match (event.kind, known) {
            (Kind::State(state), _) => (state, event.message),
            (Kind::Ask, _) => {
                let message = event.step.as_ref().map(|s| clean(&s.text, MAX_MESSAGE));
                (State::Waiting, message.unwrap_or_default())
            }
            (Kind::Step, Some(i)) => {
                // Late, after the end of the turn, it is no news.
                if let State::Running | State::Waiting = self.list[i].state {
                    if let Some(step) = &event.step {
                        self.list[i].did[step.phase()] = true;
                    }
                    let steps = &mut self.list[i].steps;
                    steps.extend(event.step);
                    steps.drain(..steps.len().saturating_sub(STEPS));
                }
                return;
            }
            (Kind::Resumed, Some(i)) if self.list[i].state == State::Waiting => {
                (State::Running, String::new())
            }
            (Kind::Ended, Some(i)) => {
                self.settle(&event.agent, &event.id, now);
                // What it did last stays to be read. What it did not finish is over.
                match self.list[i].state {
                    State::Done | State::Failed => self.list[i].open = false,
                    State::Running | State::Waiting => drop(self.list.remove(i)),
                }
                return;
            }
            // Late, or from before the island started.
            _ => return,
        };
        if state != State::Waiting {
            self.settle(&event.agent, &event.id, now);
        }
        let old = known.map(|i| self.list.remove(i));
        let mut steps = old.as_ref().map_or(vec![], |a| a.steps.clone());
        let mut did = old.as_ref().map_or([false; 3], |a| a.did);
        // A prompt starts a new turn.
        if event.kind == Kind::State(State::Running) {
            steps.clear();
            did = [false; 3];
        }
        self.list.insert(
            0,
            Agent {
                since: match &old {
                    Some(old) if old.state == state => old.since,
                    _ => now,
                },
                // The folder can be missing from an event.
                folder: match old {
                    Some(old) if event.folder.is_empty() => old.folder,
                    _ => event.folder,
                },
                agent: event.agent,
                id: event.id,
                state,
                message,
                open: true,
                steps,
                did,
            },
        );
        if self.list.len() > MAX_AGENTS {
            let closed = self.list.iter().rposition(|a| !a.open);
            let gone = self.list.remove(closed.unwrap_or(MAX_AGENTS));
            self.settle(&gone.agent, &gone.id, now);
        }
    }
}

/// The file of an agent and what to add there, for the user to paste. `exe` is the path of the
/// island. "codex-notify" only tells when Codex is done, for versions without hooks.
pub fn setup(agent: &str, exe: &str) -> Option<(&'static str, String)> {
    let hooks = |exe: &str, events: &[(&str, &str)]| {
        let entry = |(event, extra): &(&str, &str)| {
            let (time, quick) = match *event {
                // The most frequent ones never make the agent wait, and harm nothing when late.
                "PreToolUse" | "PostToolBatch" => (5, r#", "async": true"#),
                // The user has to read and click.
                "PermissionRequest" => (ASK_TIME.as_secs() + 10, ""),
                _ => (5, ""),
            };
            format!(
                r#"    "{event}": [{{ {extra}"hooks": [{{ "type": "command", "command": {exe}, "args": ["--agent-event", "claude"], "timeout": {time}{quick} }}] }}]"#
            )
        };
        events.iter().map(entry).collect::<Vec<_>>().join(",\n")
    };
    // The strings of JSON are also those of TOML.
    let quoted = Json::from(exe).to_string();
    match agent {
        "claude" => Some((
            r"%USERPROFILE%\.claude\settings.json",
            format!(
                "{{\n  \"hooks\": {{\n{}\n  }}\n}}\n",
                hooks(
                    &quoted,
                    &[
                        ("UserPromptSubmit", ""),
                        (
                            "Notification",
                            r#""matcher": "permission_prompt|elicitation_dialog|elicitation_url_dialog|agent_needs_input", "#,
                        ),
                        ("PreToolUse", ""),
                        ("PermissionRequest", ""),
                        ("PostToolBatch", ""),
                        ("Stop", ""),
                        ("StopFailure", ""),
                        ("Interrupt", ""),
                        ("SessionEnd", ""),
                    ]
                )
            ),
        )),
        "codex" => {
            let line = Json::from(&*format!("\"{exe}\" --agent-event codex")).to_string();
            let events = [
                ("UserPromptSubmit", 5),
                ("PermissionRequest", 5),
                ("PostToolUse", 5),
                ("Stop", 5),
                // Codex allows no more than 3 seconds here.
                ("Interrupt", 3),
                ("SessionEnd", 5),
            ];
            let entry = |(event, timeout)| {
                format!(
                    "[[hooks.{event}]]\n[[hooks.{event}.hooks]]\ntype = \"command\"\ncommand = {line}\ntimeout = {timeout}\n"
                )
            };
            let text = events.map(entry).join("\n");
            Some((r"%USERPROFILE%\.codex\config.toml", text))
        }
        "codex-notify" => Some((
            r"%USERPROFILE%\.codex\config.toml",
            format!("notify = [{quoted}, \"--agent-event\", \"codex\"]\n"),
        )),
        "antigravity" => {
            let line = Json::from(&*format!("\"{exe}\" --agent-event antigravity"));
            let hook = object([
                ("type", "command".into()),
                ("command", line),
                ("timeout", Json::Number(5.0)),
            ]);
            let events = ["PreInvocation", "Stop"].map(|e| (e, Json::Array(vec![hook.clone()])));
            let text = format!("{:#}\n", object([("orbit", object(events))]));
            Some((r"%USERPROFILE%\.gemini\config\hooks.json", text))
        }
        "hermes" => {
            // Older versions lose the backslashes. The strings of JSON are also those of YAML.
            let exe = exe.replace('\\', "/");
            let line = Json::from(&*format!("\"{exe}\" --agent-event hermes"));
            let events = [
                "pre_llm_call",
                "pre_approval_request",
                "post_approval_response",
                "on_session_end",
                "on_session_finalize",
            ];
            let entry = |e| format!("  {e}:\n    - command: {line}\n      timeout: 5\n");
            let text = format!("hooks:\n{}", events.map(entry).concat());
            Some((r"%LOCALAPPDATA%\hermes\config.yaml", text))
        }
        _ => None,
    }
}

/// One of our hooks in the settings of Claude Code, from this island or an older one.
fn is_ours(hook: &Json) -> bool {
    let args = hook.list("args");
    args == ["--agent-event".into(), "claude".into()]
}

/// The settings of Claude Code with our hooks for `exe`, or without them, and all the rest as it
/// was. `None` when their form is not the one we know: they are left alone.
fn with_hooks(settings: Json, exe: Option<&str>) -> Option<Json> {
    let Json::Object(mut all) = settings else {
        return None;
    };
    let at = all.iter().position(|(key, _)| key == "hooks");
    let mut events = match at.map(|i| all[i].1.clone()) {
        Some(Json::Object(events)) => events,
        Some(_) => return None,
        None => vec![],
    };
    events.retain_mut(|(_, groups)| {
        let Json::Array(groups) = groups else {
            return true;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Json::Object(fields) = group else {
                return true;
            };
            let hooks = fields.iter_mut().find(|(key, _)| key == "hooks");
            let Some((_, Json::Array(hooks))) = hooks else {
                return true;
            };
            let before = hooks.len();
            hooks.retain(|h| !is_ours(h));
            hooks.len() == before || !hooks.is_empty()
        });
        groups.len() == before || !groups.is_empty()
    });
    if let Some(exe) = exe {
        let (_, text) = setup("claude", exe)?;
        let Json::Object(ours) = parse_json(text.as_bytes())?.get("hooks")?.clone() else {
            return None;
        };
        for (event, new) in ours {
            match events.iter_mut().find(|(name, _)| *name == event) {
                Some((_, Json::Array(groups))) => {
                    if let Json::Array(new) = new {
                        groups.extend(new);
                    }
                }
                Some(_) => return None,
                None => events.push((event, new)),
            }
        }
    }
    match at {
        Some(i) if events.is_empty() => drop(all.remove(i)),
        Some(i) => all[i].1 = Json::Object(events),
        None if events.is_empty() => {}
        None => all.push(("hooks".into(), Json::Object(events))),
    }
    Some(Json::Object(all))
}

/// The settings of Claude Code with our status line, or without it. One of the user is never
/// touched.
fn with_status(settings: Json, command: Option<&str>) -> Result<Json, Refused> {
    let Json::Object(mut all) = settings else {
        return Err(Refused::Unreadable);
    };
    let line = |command: &str| object([("type", "command".into()), ("command", command.into())]);
    let ours = |line: &Json| {
        let command = line.str("command");
        command.is_some_and(|c| c.ends_with(LIMITS_ARGUMENT))
    };
    let at = all.iter().position(|(key, _)| key == "statusLine");
    match (at, command) {
        (Some(i), Some(command)) if ours(&all[i].1) => all[i].1 = line(command),
        (Some(i), None) if ours(&all[i].1) => drop(all.remove(i)),
        (Some(_), Some(_)) => return Err(Refused::OwnStatus),
        (None, Some(command)) => all.push(("statusLine".into(), line(command))),
        (_, None) => {}
    }
    Ok(Json::Object(all))
}

/// A line of our setups for Codex.
fn is_codex(line: &str) -> bool {
    let line = line.trim();
    line.contains("--agent-event") && line.contains("codex") && !line.starts_with('#')
}

/// The settings of Codex with our hooks for `exe`, or without them nor our `notify`, and all the
/// rest as it was. `None` when what is there could not take them, or is not as we wrote it.
fn with_codex(settings: &str, exe: Option<&str>) -> Option<String> {
    let ours = exe.and_then(|exe| Some(setup("codex", exe)?.1));
    if ours.as_ref().is_some_and(|ours| settings.contains(ours)) {
        return Some(settings.into());
    }
    let lines: Vec<&str> = settings.split_inclusive('\n').collect();
    let line = |i: usize| lines.get(i).map_or("", |l| l.trim());
    let (mut kept, mut i) = (String::new(), 0);
    while i < lines.len() {
        let event = line(i).strip_prefix("[[hooks.");
        let event = event.and_then(|e| e.strip_suffix("]]"));
        let inside = event.map(|e| format!("[[hooks.{e}.hooks]]"));
        if line(i).starts_with("notify") && is_codex(line(i)) {
            i += 1;
        } else if inside.as_ref().is_some_and(|inside| line(i + 1) == inside)
            && line(i + 2).starts_with("type")
            && line(i + 3).starts_with("command")
            && is_codex(line(i + 3))
            && line(i + 4).starts_with("timeout")
        {
            i += 5;
            while i < lines.len() && line(i).is_empty() {
                i += 1;
            }
            // What the user added under ours would lose its beginning.
            let alone = line(i).is_empty() || line(i).starts_with(['[', '#']);
            if !alone || inside.is_some_and(|inside| line(i) == inside) {
                return None;
            }
        } else {
            kept.push_str(lines[i]);
            i += 1;
        }
    }
    if kept.lines().any(is_codex) {
        return None;
    }
    let Some(ours) = ours else {
        return Some(kept);
    };
    // Hooks written another way cannot be followed by ours: Codex would not start.
    let mut top = true;
    for line in kept.trim_start_matches('\u{feff}').lines().map(str::trim) {
        let table = line.starts_with('[');
        top &= !table;
        let name = line.trim_start_matches('[').trim_start();
        let name = name.trim_start_matches(['"', '\'']);
        let fits = line.starts_with("[[hooks.") || line.starts_with("[hooks.state");
        if name.starts_with("hooks") && (top || table && !fits) {
            return None;
        }
    }
    if !kept.is_empty() {
        kept.truncate(kept.trim_end().len());
        kept.push_str("\n\n");
    }
    Some(kept + &ours)
}

/// Changes the settings of Codex at `path`. A copy of what was there before stays next to them.
fn connect_codex_at(path: &Path, exe: Option<&str>) -> Result<(), Refused> {
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(Refused::NoProgram);
    }
    let path = &path.canonicalize().unwrap_or(path.into());
    let old = match std::fs::read(path) {
        Ok(text) => String::from_utf8(text).map_err(|_| Refused::Unreadable)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(Refused::NotSaved),
    };
    let new = with_codex(&old, exe).ok_or(Refused::Unreadable)?;
    if new == old {
        return Ok(());
    }
    let first = !old.lines().any(is_codex) && path.exists();
    if first && std::fs::copy(path, path.with_extension("toml.orbit-backup")).is_err() {
        return Err(Refused::NotSaved);
    }
    crate::store::replace_file(path, new.as_bytes()).map_err(|_| Refused::NotSaved)
}

/// One of our setups in the settings of Codex calls this very program.
fn codex_calls(settings: &str, exe: &str) -> bool {
    let exe = Json::from(exe).to_string();
    let exe = exe.trim_matches('"');
    settings.lines().any(|l| is_codex(l) && l.contains(exe))
}

const LIMITS_ARGUMENT: &str = " --claude-limits";

/// Claude Code gives this line to Git Bash, or to PowerShell without it. No quotes suit both, so
/// the path must not need any.
fn status_command(exe: &str) -> Option<String> {
    let exe = exe.replace('\\', "/");
    let plain = |c: char| c.is_alphanumeric() || "/:._-~".contains(c);
    (exe.chars().all(plain) && !exe.starts_with("//")).then(|| exe + LIMITS_ARGUMENT)
}

/// Our hooks are in the settings of Claude Code, as last read or written.
#[cfg(windows)]
static CONNECTED: AtomicBool = AtomicBool::new(false);

/// The same for Codex.
#[cfg(windows)]
static CODEX: AtomicBool = AtomicBool::new(false);

/// The same for our status line.
#[cfg(windows)]
static LIMITS: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
pub fn limits_connected() -> bool {
    LIMITS.load(Relaxed)
}

#[cfg(windows)]
pub fn connected() -> bool {
    CONNECTED.load(Relaxed)
}

#[cfg(windows)]
pub fn codex_connected() -> bool {
    CODEX.load(Relaxed)
}

#[cfg(windows)]
fn codex_settings() -> Option<PathBuf> {
    let folder = std::env::var_os("CODEX_HOME").map(PathBuf::from);
    let home = || Some(Path::new(&std::env::var_os("USERPROFILE")?).join(".codex"));
    Some(folder.or_else(home)?.join("config.toml"))
}

/// Connects Codex to this island, or disconnects it.
#[cfg(windows)]
pub fn connect_codex(on: bool) -> Result<(), Refused> {
    let path = codex_settings().ok_or(Refused::NoProgram)?;
    let exe = std::env::current_exe().map_err(|_| Refused::NotSaved)?;
    let exe = exe.to_str().ok_or(Refused::NotSaved)?;
    connect_codex_at(&path, on.then_some(exe))?;
    CODEX.store(on, Relaxed);
    Ok(())
}

/// The settings of the user, which the terminal and the Code tab of the desktop app share.
#[cfg(windows)]
fn claude_settings() -> Option<PathBuf> {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let home = || Some(Path::new(&std::env::var_os("USERPROFILE")?).join(".claude"));
    Some(folder.or_else(home)?.join("settings.json"))
}

fn read_settings(path: &Path) -> Result<Json, Refused> {
    match std::fs::read(path) {
        Ok(text) => {
            let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
            parse_json(text).ok_or(Refused::Unreadable)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Json::Object(vec![])),
        Err(_) => Err(Refused::NotSaved),
    }
}

/// Adds our hooks for `exe` to the settings at `path`, or takes them away.
fn connect_at(path: &Path, exe: Option<&str>) -> Result<(), Refused> {
    change_settings(path, |old| with_hooks(old, exe).ok_or(Refused::Unreadable))
}

/// Changes the settings at `path`. A copy of what was there before we came stays next to them.
fn change_settings(
    path: &Path,
    change: impl FnOnce(Json) -> Result<Json, Refused>,
) -> Result<(), Refused> {
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(Refused::NoProgram);
    }
    // A link to a file kept elsewhere stays a link.
    let path = &path.canonicalize().unwrap_or(path.into());
    let old = read_settings(path)?;
    let clean = with_hooks(old.clone(), None).ok_or(Refused::Unreadable)?;
    let clean = with_status(clean, None)?;
    let new = change(old.clone())?;
    if new == old {
        return Ok(());
    }
    let first = clean == old && path.exists();
    if first && std::fs::copy(path, path.with_extension("json.orbit-backup")).is_err() {
        return Err(Refused::NotSaved);
    }
    crate::store::replace_file(path, format!("{new:#}\n").as_bytes()).map_err(|_| Refused::NotSaved)
}

/// Connects Claude Code to this island, or disconnects it.
#[cfg(windows)]
pub fn connect(on: bool) -> Result<(), Refused> {
    let path = claude_settings().ok_or(Refused::NoProgram)?;
    let exe = std::env::current_exe().map_err(|_| Refused::NotSaved)?;
    let exe = exe.to_str().ok_or(Refused::NotSaved)?;
    connect_at(&path, on.then_some(exe))?;
    CONNECTED.store(on, Relaxed);
    Ok(())
}

/// Sets our status line, which gives us the limits of the plan (see `plans`), or removes it.
#[cfg(windows)]
pub fn connect_limits(on: bool) -> Result<(), Refused> {
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    let path = claude_settings().ok_or(Refused::NoProgram)?;
    let exe = std::env::current_exe().map_err(|_| Refused::NotSaved)?;
    let command = || {
        // The short name of a path has no space, on disks that keep one.
        let mut short = [0; 1024];
        let long = windows::core::HSTRING::from(exe.as_path());
        let n = unsafe { GetShortPathNameW(&long, Some(&mut short)) } as usize;
        let short = String::from_utf16_lossy(short.get(..n).unwrap_or_default());
        let short = Some(short).filter(|s| !s.is_empty());
        let command = exe.to_str().and_then(status_command);
        let command = command.or_else(|| status_command(&short?));
        command.ok_or(Refused::OddPath)
    };
    let command = on.then(command).transpose()?;
    change_settings(&path, |old| with_status(old, command.as_deref()))?;
    LIMITS.store(on, Relaxed);
    Ok(())
}

/// At the start: whether Claude Code is connected, and to this program if the island was moved or
/// replaced since. Codex is only looked at, as it asks the user again after any change, unless it
/// calls Ilot, the former name of this program, which is gone.
#[cfg(windows)]
pub fn check_connection() {
    let codex = || {
        let text = std::fs::read_to_string(codex_settings()?).ok()?;
        if codex_calls(&text, "\\ilot.exe") {
            let done = connect_codex(true);
            return Some(
                done.inspect_err(|e| crate::log(&format!("codex: {}", e.label(false))))
                    .is_ok(),
            );
        }
        Some(codex_calls(&text, std::env::current_exe().ok()?.to_str()?))
    };
    CODEX.store(codex() == Some(true), Relaxed);
    let held = claude_settings().and_then(|path| read_settings(&path).ok());
    let limits = held.as_ref();
    let limits = limits.is_some_and(|s| with_status(s.clone(), None).is_ok_and(|c| c != *s));
    LIMITS.store(limits, Relaxed);
    if limits && let Err(e) = connect_limits(true) {
        crate::log(&format!("claude limits: {}", e.label(false)));
    }
    let ours = held.is_some_and(|s| with_hooks(s.clone(), None).is_some_and(|clean| clean != s));
    CONNECTED.store(ours, Relaxed);
    if ours && let Err(e) = connect(true) {
        crate::log(&format!("claude code: {}", e.label(false)));
    }
}

/// How to use the copied `setup`.
pub fn setup_help(agent: &str, french: bool) -> &'static str {
    match (agent, french) {
        ("codex-notify", true) => {
            "Colle-le tout en haut de config.toml. Il ne peut y avoir qu'une ligne «\u{a0}notify\u{a0}»."
        }
        ("codex-notify", false) => {
            "Paste it at the very top of config.toml. There can be only one \"notify\" line."
        }
        ("antigravity", true) => {
            "Colle-le dans .gemini\\config\\hooks.json, dans ton dossier d'utilisateur. Crée ce fichier s'il manque ; sinon ajoute seulement la partie «\u{a0}orbit\u{a0}». L'îlot dit quand Antigravity travaille et quand il a fini, pas quand il attend une permission. Certaines versions de l'app ignorent ces réglages : l'outil en ligne de commande agy les suit."
        }
        ("antigravity", false) => {
            "Paste it in .gemini\\config\\hooks.json, in your user folder. Create this file if it is missing; otherwise add only the \"orbit\" part. The island tells when Antigravity works and when it is done, not when it waits for a permission. Some versions of the app ignore these settings: the agy command line tool follows them."
        }
        ("hermes", true) => {
            "Colle-le à la fin de config.yaml, dans %LOCALAPPDATA%\\hermes. Si ce fichier a déjà une ligne «\u{a0}hooks:\u{a0}», ajoute le reste en dessous d'elle. Relance Hermes, qui te demande alors de l'autoriser."
        }
        ("hermes", false) => {
            "Paste it at the end of config.yaml, in %LOCALAPPDATA%\\hermes. If this file already has a \"hooks:\" line, add the rest under it. Restart Hermes, which then asks you to allow it."
        }
        (_, true) => {
            "Colle-le à la fin de config.toml, puis tape /hooks dans Codex pour l'autoriser."
        }
        (_, false) => "Paste it at the end of config.toml, then type /hooks in Codex to trust it.",
    }
}

/// Copies the `setup` of an agent and returns the file it goes in.
#[cfg(windows)]
pub fn copy_setup(agent: &str, clipboard: &crate::clipboard::Clipboard) -> Option<&'static str> {
    let exe = std::env::current_exe().ok()?;
    let (file, text) = setup(agent, exe.to_str()?)?;
    clipboard.send(crate::clipboard::Action::Copy(text));
    Some(file)
}

/// Why nothing was done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refused {
    /// Two at once on the same session would lose messages.
    StillOpen,
    /// This agent documents no way to do it.
    NotOffered,
    /// The folder of the session is gone, or on another system such as WSL.
    NoFolder,
    NoProgram,
    Empty,
    Failed,
    /// The settings of the agent are not in a form we know.
    Unreadable,
    NotSaved,
    /// The user has a status line already.
    OwnStatus,
    /// The path of the island holds a space or a sign that a status line does not allow.
    OddPath,
}

impl Refused {
    pub fn label(self, french: bool) -> &'static str {
        match (self, french) {
            (Refused::StillOpen, true) => "Session encore ouverte : réponds dans sa fenêtre",
            (Refused::StillOpen, false) => "Session still open: answer in its window",
            (Refused::NotOffered, true) => "Pas possible depuis l'îlot avec cet agent",
            (Refused::NotOffered, false) => "Not possible from the island with this agent",
            (Refused::NoFolder, true) => "Dossier introuvable sur ce PC",
            (Refused::NoFolder, false) => "Folder not found on this PC",
            (Refused::NoProgram, true) => "Programme de l'agent introuvable",
            (Refused::NoProgram, false) => "Program of the agent not found",
            (Refused::Empty, true) => "Message vide",
            (Refused::Empty, false) => "Empty message",
            (Refused::Failed, true) => "L'agent a refusé",
            (Refused::Failed, false) => "The agent refused",
            (Refused::Unreadable, true) => "Réglages de l'agent illisibles : rien n'a été changé",
            (Refused::Unreadable, false) => {
                "Settings of the agent not readable: nothing was changed"
            }
            (Refused::NotSaved, true) => "Réglages de l'agent non enregistrés",
            (Refused::NotSaved, false) => "Settings of the agent not saved",
            (Refused::OwnStatus, true) => {
                "Tu as déjà ta propre ligne d'état dans Claude Code : rien n'a été changé"
            }
            (Refused::OwnStatus, false) => {
                "You already have your own status line in Claude Code: nothing was changed"
            }
            (Refused::OddPath, true) => {
                "Mets ORBIT dans un dossier sans espace ni signe spécial, puis réessaie"
            }
            (Refused::OddPath, false) => {
                "Move ORBIT to a folder without spaces or special signs, then try again"
            }
        }
    }
}

/// Program and arguments that send the next message of a closed session, read on the input: it
/// never becomes an argument. No option widens what the agent may do: with nobody to ask, it
/// refuses what needs a permission.
fn reply_command(agent: &Agent) -> Result<(&'static str, Vec<&str>), Refused> {
    if agent.open {
        return Err(Refused::StillOpen);
    }
    let id = plain_id(&agent.id).ok_or(Refused::NotOffered)?;
    match agent.agent.as_str() {
        "claude" => Ok((
            "claude",
            // The settings of the user could say to skip permissions.
            vec!["-p", "--permission-mode", "default", "--resume", id],
        )),
        "codex" => Ok((
            "codex",
            vec!["exec", "--sandbox", "read-only", "resume", id, "-"],
        )),
        _ => Err(Refused::NotOffered),
    }
}

/// An id that cannot be taken for an option, nor for something else by a .cmd file.
fn plain_id(id: &str) -> Option<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (id.bytes().all(plain) && !id.is_empty() && !id.starts_with('-')).then_some(id)
}

/// A folder of this PC. A network path would send the name of the user to a server.
fn local_folder(folder: &str) -> Option<&Path> {
    let path = Path::new(folder);
    let network = folder.starts_with("\\\\") || folder.starts_with("//");
    (!network && path.is_absolute() && path.is_dir()).then_some(path)
}

/// The program of an agent, from PATH or where its installer puts it.
pub fn program(name: &str) -> Option<OsString> {
    if cfg!(not(windows)) {
        return Some(name.into());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let known = [("USERPROFILE", r".local\bin"), ("APPDATA", "npm")];
    let known = known.map(|(root, rest)| Some(Path::new(&std::env::var_os(root)?).join(rest)));
    let mut folders = std::env::split_paths(&path).chain(known.into_iter().flatten());
    folders.find_map(|folder| {
        let files = ["exe", "cmd"].map(|end| folder.join(format!("{name}.{end}")));
        // A relative entry depends on the current folder, which anyone can fill.
        let found = files
            .into_iter()
            .find(|f| folder.is_absolute() && f.is_file());
        found.map(Into::into)
    })
}

/// Without a window nor anything to read or write.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    command
}

/// The answers the island sent, while the agents work on them.
#[derive(Clone, Default)]
pub struct Runner(Arc<Mutex<Vec<(String, String, u32)>>>);

impl Runner {
    /// Sends the next message of a session whose window is closed. Its hooks then report as
    /// usual. `ended` gets false if the agent failed, on another thread.
    pub fn reply(
        &self,
        agent: &Agent,
        text: &str,
        ended: impl FnOnce(bool) + Send + 'static,
    ) -> Result<(), Refused> {
        let text: String = text.trim().chars().take(MAX_PROMPT).collect();
        if text.is_empty() {
            return Err(Refused::Empty);
        }
        let (name, args) = reply_command(agent)?;
        let folder = local_folder(&agent.folder).ok_or(Refused::NoFolder)?;
        let program = program(name).ok_or(Refused::NoProgram)?;
        let mut runs = self.0.lock().unwrap();
        // The hook that says it is open again has not come yet.
        if runs
            .iter()
            .any(|(a, id, _)| *a == agent.agent && *id == agent.id)
        {
            return Err(Refused::StillOpen);
        }
        let mut child = quiet(program)
            .args(args)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Refused::NoProgram)?;
        let pid = child.id();
        runs.push((agent.agent.clone(), agent.id.clone(), pid));
        drop(runs);
        let runs = self.0.clone();
        std::thread::spawn(move || {
            if let Some(mut input) = child.stdin.take() {
                // Fails if the agent stopped already: its exit code tells.
                let _ = input.write_all(text.as_bytes());
            }
            let good = child.wait().is_ok_and(|status| status.success());
            // While `child` lives, Windows gives its number to no other process.
            runs.lock().unwrap().retain(|(_, _, p)| *p != pid);
            drop(child);
            ended(good);
        });
        Ok(())
    }

    /// Stops an answer sent from here, or a background session of Claude Code. Nothing else can
    /// be stopped from outside. `ended` runs on another thread.
    pub fn stop(&self, agent: &Agent, ended: impl FnOnce(Result<(), Refused>) + Send + 'static) {
        let (runs, agent) = (self.0.clone(), agent.clone());
        std::thread::spawn(move || {
            let runs = runs.lock().unwrap();
            let ours = runs
                .iter()
                .find(|(a, id, _)| *a == agent.agent && *id == agent.id);
            if let Some((_, _, pid)) = ours {
                // Held until then, the lock keeps this process number ours.
                let result = kill(*pid);
                drop(runs);
                return ended(result);
            }
            drop(runs);
            ended(stop_background(&agent));
        });
    }
}

/// With what it started: a tool would go on without its agent.
fn kill(pid: u32) -> Result<(), Refused> {
    let mut command = if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").ok_or(Refused::Failed)?;
        let mut command = quiet(Path::new(&root).join(r"System32\taskkill.exe"));
        command.args(["/T", "/F", "/PID"]);
        command
    } else {
        quiet("kill")
    };
    match command.arg(pid.to_string()).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(Refused::Failed),
    }
}

fn stop_background(agent: &Agent) -> Result<(), Refused> {
    if agent.agent != "claude" {
        return Err(Refused::NotOffered);
    }
    let program = program("claude").ok_or(Refused::NoProgram)?;
    let list = quiet(&program)
        .args(["agents", "--json"])
        .stdout(Stdio::piped())
        .output();
    let list = list.map_err(|_| Refused::Failed)?.stdout;
    let id = background_id(&list, &agent.id).ok_or(Refused::NotOffered)?;
    match quiet(program).args(["stop", &id]).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(Refused::Failed),
    }
}

/// The short id of a session in `claude agents --json`. Only background sessions have one.
fn background_id(list: &[u8], session: &str) -> Option<String> {
    let Json::Array(list) = parse_json(list)? else {
        return None;
    };
    let entry = list.iter().find(|e| e.str("sessionId") == Some(session))?;
    entry.str("id").and_then(plain_id).map(Into::into)
}

/// The link of an agent that opens a new discussion with a text the user still has to send.
fn new_link(agent: &str, folder: &str, prompt: &str) -> Option<String> {
    let prompt: String = prompt.chars().take(MAX_PROMPT).collect();
    let (prompt, folder) = (encode(&prompt), encode(folder));
    match agent {
        "claude" => Some(format!("claude-cli://open?cwd={folder}&q={prompt}")),
        "codex" => Some(format!("codex://new?path={folder}&prompt={prompt}")),
        _ => None,
    }
}

/// Opens a new discussion in the app or the terminal of the agent. `Failed` when it has not
/// registered its links: Claude Code does so at the first message typed in it.
#[cfg(windows)]
pub fn open_new(agent: &str, folder: &str, prompt: &str) -> Result<(), Refused> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    local_folder(folder).ok_or(Refused::NoFolder)?;
    let link = HSTRING::from(new_link(agent, folder, prompt).ok_or(Refused::NotOffered)?);
    let result = unsafe { ShellExecuteW(None, w!("open"), &link, None, None, SW_SHOWNORMAL) };
    // Not a handle: Windows returns more than 32 for a success.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(Refused::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn hook(agent: &str, json: &str) -> Option<Event> {
        Event::from_hook(agent, &parse_json(json.as_bytes()).unwrap())
    }

    fn claude(event: &str, rest: &str) -> Event {
        let json = format!(
            r#"{{"session_id":"s1","cwd":"C:\\Dev\\orbit","hook_event_name":"{event}"{rest}}}"#
        );
        hook("claude", &json).unwrap()
    }

    #[test]
    fn a_turn_from_prompt_to_answer() {
        let (mut agents, t0) = (Agents::default(), Instant::now());
        let at = |s| t0 + Duration::from_secs(s);
        agents.apply(claude("UserPromptSubmit", r#","prompt":"Fix\n it""#), t0);
        let a = &agents.list()[0];
        assert_eq!(
            (a.state, &a.message[..], a.open),
            (State::Running, "Fix it", true)
        );
        assert_eq!((a.name(), a.folder_name()), ("Claude Code", "orbit"));
        let ask =
            r#","notification_type":"permission_prompt","message":"Claude needs your permission""#;
        agents.apply(claude("Notification", ask), at(1));
        assert_eq!(agents.list()[0].state, State::Waiting);
        agents.apply(claude("PostToolBatch", ""), at(2));
        assert_eq!(agents.list()[0].state, State::Running);
        agents.apply(
            claude("Stop", r#","last_assistant_message":"Fixed.""#),
            at(3),
        );
        // Late, in the background: the answer stays.
        agents.apply(claude("PostToolBatch", ""), at(4));
        agents.apply(claude("SessionEnd", r#","reason":"other""#), at(5));
        let a = &agents.list()[0];
        assert_eq!(
            (a.state, &a.message[..], a.open),
            (State::Done, "Fixed.", false)
        );
        assert_eq!(a.since, at(3));
        // Closed in the middle of a turn, there is nothing to read.
        agents.apply(claude("UserPromptSubmit", ""), at(6));
        agents.apply(claude("SessionEnd", ""), at(7));
        assert!(agents.list().is_empty());
        agents.apply(claude("SessionEnd", ""), at(8));
        agents.apply(claude("PostToolBatch", ""), at(8));
        assert!(agents.list().is_empty());
    }

    #[test]
    fn steps_of_a_turn() {
        let (mut agents, now) = (Agents::default(), Instant::now());
        let step = |tool: &str, input: &str| {
            let rest = format!(r#","tool_name":"{tool}","tool_input":{input}"#);
            let event = claude("PreToolUse", &rest);
            assert_eq!(Event::from_json(&event.to_json()), Some(event.clone()));
            event
        };
        agents.apply(step("Read", "{}"), now);
        assert!(agents.list().is_empty(), "from before the island started");
        agents.apply(claude("UserPromptSubmit", ""), now);
        for i in 0..9 {
            agents.apply(step("Bash", &format!(r#"{{"command":"echo\n {i}"}}"#)), now);
        }
        let edit = r#"{"file_path":"C:\\a\\b.rs","old_string":"x\n  y","new_string":"x\n  z\nw"}"#;
        agents.apply(step("Edit", edit), now);
        let steps = &agents.list()[0].steps;
        assert_eq!((steps.len(), &steps[2].text[..]), (STEPS, "echo 8"));
        let last = Step {
            tool: "Edit".into(),
            text: "b.rs".into(),
            removed: "y".into(),
            added: "z".into(),
        };
        assert_eq!((&steps[3], last.label(true)), (&last, "Modifie"));
        assert_eq!(
            step("mcp__a__do_it", "null").step.unwrap().label(true),
            "do_it"
        );
        agents.apply(claude("Stop", ""), now);
        agents.apply(step("Read", "{}"), now);
        assert_eq!(agents.list()[0].steps.len(), STEPS);
        assert_eq!(agents.list()[0].state, State::Done);
        agents.apply(claude("UserPromptSubmit", ""), now);
        assert!(agents.list()[0].steps.is_empty());
    }

    #[test]
    fn a_question_is_shown_whole_or_not_allowed() {
        let asked = |tool: &str, input: &str| {
            Step::asked(tool, &parse_json(input.as_bytes()).unwrap()).text
        };
        assert_eq!(
            asked("Bash", r#"{"command":"ls","description":"safe"}"#),
            "ls"
        );
        let odd = r#"{"command":"ls","dangerouslyDisableSandbox":true}"#;
        assert!(asked("Bash", odd).contains("dangerouslyDisableSandbox"));
        let edit = r#"{"file_path":"a","old_string":"b","new_string":"c\nd","replace_all":false}"#;
        assert_eq!(asked("Edit", edit), "a\n- b\n+ c\n+ d");
        assert!(asked("Edit", &edit.replace("false", "true")).contains("replace_all"));
        assert!(asked("mcp__x", r#"{"a":1}"#).contains("\"a\""));

        assert_eq!(
            fold("é\tb\r\n\nc\n"),
            (vec!["é    b".into(), "".into(), "c".into()], true)
        );
        let (lines, whole) = fold(&"x".repeat(COLUMNS * 2));
        assert_eq!((lines.len(), whole), (2, true));
        let most = "x".repeat(COLUMNS * LINES);
        assert!(fold(&most).1 && !fold(&(most.clone() + "x")).1 && !fold(&(most + "\ny")).1);
        assert_eq!(fold(&"a\n".repeat(LINES + 1)).0.len(), LINES);
        for hidden in [
            "a\u{202e}b",
            "a\rb",
            "a\u{200b}",
            "a\u{ad}",
            "a\u{1b}[8m",
            "аb",
        ] {
            assert!(!fold(hidden).1, "{hidden:?}");
        }
    }

    #[test]
    fn choices_are_shown_or_left_to_the_window() {
        let read = |question: &str, options: &str| {
            let text =
                format!(r#"{{"questions":[{{"question":"{question}","options":[{options}]}}]}}"#);
            let rest = format!(r#","tool_name":"AskUserQuestion","tool_input":{text}"#);
            let event = claude("PermissionRequest", &rest);
            assert_eq!(Event::from_json(&event.to_json()), Some(event.clone()));
            let choices = Choice::read(&parse_json(text.as_bytes()).unwrap());
            assert_eq!(event.asks(), choices.is_some());
            choices.map(|mut all| all.remove(0))
        };
        let two = r#"{"label":"A","description":"a"},{"label":"B"}"#;
        let plain = read("Which\\none? 👍", two).unwrap();
        assert_eq!(plain.lines, ["Which one? 👍"]);
        assert_eq!((plain.answers[1].hint.len(), plain.many), (0, false));
        let long = "word ".repeat(100);
        let four = [1, 2, 3, 4].map(|i| format!(r#"{{"label":"{i}","description":"{long}"}}"#));
        let tall = read("Which?", &four.join(",")).unwrap();
        assert!(tall.height() <= ROOM);
        assert!(
            tall.answers
                .iter()
                .all(|a| a.hint.last().unwrap().ends_with('…'))
        );
        for (question, options) in [
            ("", two),
            ("a\u{202e}b", two),
            (&long.repeat(2), two),
            ("?", r#"{"label":"A"}"#),
            ("?", r#"{"label":"A"},{"label":"A"}"#),
            ("?", r#"{"label":"A"},{"label":""}"#),
            ("?", r#"{"label":"A"},{"label":"B","preview":"x"}"#),
            ("?", r#"{"label":"A"},7"#),
        ] {
            assert_eq!(read(question, options), None, "{question} {options}");
        }
        assert_eq!(Choice::read(&parse_json(b"{}").unwrap()), None);

        let lines = wrap(&format!("a bb {}", "x".repeat(30)), 10.0, 100.0);
        assert_eq!(lines[0], "a bb");
        assert_eq!(lines[1..].concat(), "x".repeat(30));

        let input = parse_json(br#"{"questions":[{"question":"?","options":[{"label":"A"}]}]}"#);
        for picks in ["[]", "[[]]", "[[1]]", "[0]", "[[0],[0]]", "null"] {
            let picks = parse_json(picks.as_bytes()).unwrap();
            assert_eq!(chosen(input.as_ref().unwrap(), &picks), None);
        }
    }

    #[test]
    fn events_of_each_agent() {
        let notify = r#"{"type":"agent-turn-complete","thread-id":"t","turn-id":"1","cwd":"/a/b/","input-messages":["x"],"last-assistant-message":null}"#;
        let e = hook("codex", notify).unwrap();
        assert_eq!(
            (&e.id[..], e.kind, &e.message[..]),
            ("t", Kind::State(State::Done), "")
        );
        assert_eq!(claude("StopFailure", "").kind, Kind::State(State::Failed));
        assert_eq!(claude("Interrupt", "").kind, Kind::State(State::Done));
        let plan = claude("PermissionRequest", r#","tool_name":"ExitPlanMode""#);
        assert_eq!((plan.asks(), &plan.message[..]), (false, "ExitPlanMode"));
        let ask = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#;
        assert!(!hook("codex", ask).unwrap().asks(), "it reads no answer");
        for ignored in [
            r#"{"hook_event_name":"Notification","notification_type":"idle_prompt"}"#,
            r#"{"hook_event_name":"SessionStart"}"#,
            r#"{"hook_event_name":7}"#,
            "[]",
            "null",
        ] {
            assert_eq!(hook("claude", ignored), None, "{ignored}");
        }
        assert_eq!(Event::from_state("aider", "lost", None, None, None), None);
        assert_eq!(Event::from_state(" ", "done", None, None, None), None);
        let long = "x".repeat(5000);
        let e = Event::from_state("a", "done", Some(&long), Some(&long), Some(&long)).unwrap();
        assert_eq!((e.id.chars().count(), e.folder.len()), (MAX_ID, 0));
        assert_eq!(e.message.chars().count(), MAX_MESSAGE);
    }

    #[test]
    fn events_of_antigravity_and_hermes() {
        let kind = |agent, json: &str| hook(agent, json).map(|e| e.kind);
        let start = r#"{"hookEventName":"PreInvocation","conversationId":"c","rootConversationId":"c","cwd":"C:\\a","lastUserInput":"Fix it","invocationNum":3}"#;
        let e = hook("antigravity", start).unwrap();
        assert_eq!(
            (&e.id[..], &e.folder[..], &e.message[..]),
            ("c", r"C:\a", "Fix it")
        );
        assert_eq!(e.kind, Kind::State(State::Running));
        let stop = |rest| format!(r#"{{"hookEventName":"Stop","conversationId":"c"{rest}}}"#);
        for (rest, wanted) in [
            (r#","terminationReason":"NO_TOOL_CALL""#, Some(State::Done)),
            (r#","terminationReason":"ERROR""#, Some(State::Failed)),
            (r#","rootConversationId":"other""#, None),
        ] {
            assert_eq!(kind("antigravity", &stop(rest)), wanted.map(Kind::State));
        }
        assert_eq!(
            kind("antigravity", r#"{"hookEventName":"PostToolUse"}"#),
            None
        );

        let hermes = |event: &str, id: &str, extra: &str| {
            let json = format!(
                r#"{{"hook_event_name":"{event}","tool_name":null,"session_id":"{id}","cwd":"/a","extra":{extra}}}"#
            );
            hook("hermes", &json)
        };
        let (mut agents, now) = (Agents::default(), Instant::now());
        let states = |a: &Agents| a.list().iter().map(|a| a.state).collect::<Vec<_>>();
        // An image comes with the message as a list: its text is left out.
        for (message, shown) in [(r#""Hi""#, "Hi"), ("[{}]", "")] {
            let extra = format!(r#"{{"user_message":{message},"platform":"cli"}}"#);
            agents.apply(hermes("pre_llm_call", "s", &extra).unwrap(), now);
            assert_eq!(agents.list()[0].message, shown);
        }
        for id in ["", "s"] {
            let ask = hermes("pre_approval_request", id, r#"{"description":"delete"}"#);
            agents.apply(ask.unwrap(), now);
            assert_eq!(states(&agents)[0], State::Waiting);
            agents.apply(hermes("post_approval_response", id, "{}").unwrap(), now);
            assert_eq!(states(&agents), [State::Running]);
        }
        agents.apply(
            hermes("on_session_end", "s", r#"{"failed":true}"#).unwrap(),
            now,
        );
        assert_eq!(states(&agents), [State::Failed]);
        agents.apply(
            hermes("on_session_end", "s", r#"{"completed":true}"#).unwrap(),
            now,
        );
        agents.apply(hermes("on_session_finalize", "s", "null").unwrap(), now);
        assert_eq!(
            (states(&agents), agents.list()[0].open),
            (vec![State::Done], false)
        );
        assert_eq!(
            hermes("pre_llm_call", "x", r#"{"platform":"subagent"}"#),
            None
        );
        assert_eq!(hermes("pre_tool_call", "s", "{}"), None);
    }

    #[test]
    fn sessions_of_the_cloud() {
        let session = |state, says: &str| crate::claude_app::Session {
            id: "project/chan_1".into(),
            title: "Notes 1/2".into(),
            state,
            says: says.into(),
        };
        let now = Instant::now();
        let mut all = Agents::default();
        assert!(!all.follow_cloud(&[session(None, "")], now));
        let runs = [session(Some(State::Running), "En cours")];
        assert!(all.follow_cloud(&runs, now) && !all.follow_cloud(&runs, now));
        assert_eq!(all.list()[0].folder_name(), "Notes 1/2");
        // Once is not enough, and does not count after it ran again.
        assert!(!all.follow_cloud(&[session(None, "")], now));
        assert!(!all.follow_cloud(&runs, now));
        assert!(!all.follow_cloud(&[session(None, "")], now));
        assert!(all.follow_cloud(&[session(None, "")], now));
        assert_eq!(all.list()[0].state, State::Done);
        assert!(all.follow_cloud(&[session(Some(State::Waiting), "Attend")], now));
        assert_eq!(all.list()[0].message, "Attend");
        let news = "Claude : Attend une réponse · Notes 1/2";
        assert_eq!(all.news(&all.list()[0], true), news);
        assert_eq!(all.claude_asks(true).as_deref(), Some(news));
        // Claude Desktop was closed.
        assert!(!all.follow_cloud(&[], now) && all.follow_cloud(&[], now));
        assert!(all.list().is_empty());
    }

    #[test]
    fn the_list_stays_short() {
        let mut agents = Agents::default();
        for i in 0..30 {
            let event = |state| Event::from_state("a", state, Some(&i.to_string()), None, None);
            agents.apply(event("done").unwrap(), Instant::now());
            if i == 20 {
                agents.apply(event("end").unwrap(), Instant::now());
            }
        }
        assert_eq!(agents.list().len(), MAX_AGENTS);
        assert_eq!(agents.list()[0].id, "29");
        // The closed one left before those that are open.
        assert!(agents.list().iter().all(|a| a.id != "20"));
        agents.remove("a", "29");
        assert_eq!(agents.list()[0].id, "28");
    }

    #[test]
    fn setup_is_valid_and_quotes_the_path() {
        let exe = r"C:\Users\Zoé O'Neil\orbit.exe";
        let (_, text) = setup("claude", exe).unwrap();
        let json = parse_json(text.as_bytes()).unwrap();
        let hooks = json.get("hooks").unwrap();
        for event in [
            "UserPromptSubmit",
            "Notification",
            "PreToolUse",
            "PermissionRequest",
            "PostToolBatch",
            "Stop",
            "SessionEnd",
        ] {
            let handler = &hooks.list(event)[0].list("hooks")[0];
            assert_eq!(handler.str("command"), Some(exe));
            assert_eq!(handler.list("args").len(), 2);
        }
        let (_, text) = setup("codex", exe).unwrap();
        let line = r#"command = "\"C:\\Users\\Zoé O'Neil\\orbit.exe\" --agent-event codex""#;
        assert_eq!(text.lines().filter(|l| *l == line).count(), 6);
        assert!(
            setup("codex-notify", exe)
                .unwrap()
                .1
                .starts_with("notify = [\"C:\\\\")
        );
        let (_, text) = setup("antigravity", exe).unwrap();
        let json = parse_json(text.as_bytes()).unwrap();
        let hook = &json.get("orbit").unwrap().list("Stop")[0];
        let line = r#""C:\Users\Zoé O'Neil\orbit.exe" --agent-event antigravity"#;
        assert_eq!(hook.str("command"), Some(line));
        let (_, text) = setup("hermes", exe).unwrap();
        let line = r#"    - command: "\"C:/Users/Zoé O'Neil/orbit.exe\" --agent-event hermes""#;
        assert_eq!(text.lines().filter(|l| *l == line).count(), 5);
        assert_eq!(setup("aider", exe), None);
    }

    #[test]
    fn codex_keeps_the_settings_of_the_user() {
        let exe = r"C:\Users\Zoé\orbit.exe";
        let (_, ours) = setup("codex", exe).unwrap();
        let mine = "model = \"x\"\r\n\r\n[features]\nhooks = true\n\n[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"mine\"\ntimeout = 5\n";
        let on = with_codex(mine, Some(exe)).unwrap();
        assert_eq!(on, format!("{mine}\n{ours}"));
        assert!(codex_calls(&on, exe) && !codex_calls(&on, r"D:\orbit.exe"));
        assert!(!codex_calls(mine, exe));
        assert_eq!(with_codex(&on, Some(exe)).unwrap(), on);
        assert_eq!(with_codex(&on, None).unwrap().trim_end(), mine.trim_end());
        // The island moved, and the older setup is there too.
        let (_, notify) = setup("codex-notify", exe).unwrap();
        assert!(codex_calls(&notify, exe));
        let moved = with_codex(&format!("{notify}{on}"), Some(r"D:\orbit.exe")).unwrap();
        assert!(!codex_calls(&moved, exe) && codex_calls(&moved, r"D:\orbit.exe"));
        assert_eq!(with_codex(&ours, None).unwrap(), "");
        assert_eq!(with_codex("", Some(exe)).unwrap(), ours);
        // Ours in between: what follows stays.
        let after = format!("{ours}\n[profiles.a]\nmodel = \"y\"\n");
        let left = with_codex(&after, None).unwrap();
        assert_eq!(left, "[profiles.a]\nmodel = \"y\"\n");
        for odd in [
            "hooks = {}\n",
            "hooks.Stop = []\n",
            "[hooks]\nStop = []\n",
            "[ hooks ]\n",
        ] {
            assert_eq!(with_codex(odd, Some(exe)), None, "{odd}");
            assert_eq!(with_codex(odd, None).as_deref(), Some(odd));
        }
        for added in ["[[hooks.SessionEnd.hooks]]\n", "async = true\n"] {
            assert_eq!(with_codex(&format!("{ours}{added}"), None), None);
        }
    }

    #[test]
    fn a_copy_of_the_settings_of_codex_is_kept() {
        let folder = std::env::temp_dir().join(format!("orbit-codex-{}", std::process::id()));
        let path = folder.join("config.toml");
        let connect = |exe| connect_codex_at(&path, exe);
        assert_eq!(connect(Some("a.exe")), Err(Refused::NoProgram));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, "model = \"x\"\n").unwrap();
        assert_eq!(connect(Some("a.exe")), Ok(()));
        assert_eq!(connect(Some("b.exe")), Ok(()));
        assert!(codex_calls(
            &std::fs::read_to_string(&path).unwrap(),
            "b.exe"
        ));
        let backup = std::fs::read_to_string(folder.join("config.toml.orbit-backup"));
        assert_eq!(backup.unwrap(), "model = \"x\"\n");
        assert_eq!(connect(None), Ok(()));
        let left = std::fs::read_to_string(&path).unwrap();
        assert_eq!(left.trim_end(), "model = \"x\"");
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(connect(Some("a.exe")), Err(Refused::Unreadable));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn those_that_wait_come_first() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let hook = || TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let (mut agents, now) = (Agents::default(), Instant::now());
        let event = |id: &str, kind| Event::new("claude", id, "", kind, "").unwrap();
        let ask = |id: &str| {
            let step = Some(Step::asked("Read", &object([("file_path", "a".into())])));
            Event {
                step,
                ..event(id, Kind::Ask)
            }
        };
        let order = |agents: &Agents| -> String {
            let all = agents.in_order().into_iter();
            all.map(|a| &a.id[..]).collect::<Vec<_>>().join(" ")
        };
        for id in ["a", "b", "c", "d"] {
            agents.apply(event(id, Kind::State(State::Running)), now);
        }
        assert_eq!(order(&agents), "d c b a");
        agents.apply(event("c", Kind::State(State::Waiting)), now);
        let first = agents.ask(ask("b"), hook(), now).unwrap();
        // It does not take the place of the one being read.
        agents.ask(ask("a"), hook(), now);
        assert_eq!(order(&agents), "b a c d");
        agents.answer(first, false, now);
        assert_eq!(order(&agents), "a c b d");
    }

    #[test]
    fn the_news_of_a_question_start_with_it() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let hook = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let (mut agents, now) = (Agents::default(), Instant::now());
        let event = |options: &str| {
            let input = format!(r#"{{"questions":[{{"question":"Tea?","options":[{options}]}}]}}"#);
            let rest = format!(r#","tool_name":"AskUserQuestion","tool_input":{input}"#);
            claude("PermissionRequest", &rest)
        };
        let news = |agents: &Agents| agents.news(&agents.list()[0], false);
        // Only its window can show this one.
        agents.apply(event(r#"{"label":"Yes"}"#), now);
        assert_eq!(news(&agents), "Claude asks : orbit");
        agents.ask(event(r#"{"label":"Yes"},{"label":"No"}"#), hook, now);
        assert_eq!(news(&agents), "Claude asks : Tea?");
        agents.apply(claude("Stop", ""), now);
        assert_eq!(news(&agents), "Claude Code : Done");
        assert_eq!(agents.claude_asks(false), None);
    }

    #[test]
    fn progress_of_a_turn() {
        let mut agents = Agents::default();
        let now = Instant::now();
        let step = |tool: &str| {
            let rest = format!(r#","tool_name":"{tool}","tool_input":{{}}"#);
            claude("PreToolUse", &rest)
        };
        let marks = |agents: &Agents| {
            let all = agents.list()[0].progress(false);
            all.into_iter().map(|p| p.1).collect::<Vec<_>>()
        };
        let running = Mark::Now(State::Running);
        agents.apply(claude("UserPromptSubmit", ""), now);
        assert_eq!(marks(&agents), [running, Mark::Ahead]);
        agents.apply(step("Read"), now);
        // Enough to forget the reading.
        for _ in 0..STEPS + 1 {
            agents.apply(step("mcp__a__b"), now);
        }
        let (did, not) = (Mark::Reached, Mark::Ahead);
        assert_eq!(marks(&agents), [did, not, running, not]);
        agents.apply(claude("StopFailure", ""), now);
        assert_eq!(marks(&agents), [did, not, did, Mark::Now(State::Failed)]);
        agents.apply(claude("UserPromptSubmit", ""), now);
        agents.apply(claude("Stop", ""), now);
        assert_eq!(marks(&agents), [did]);
    }

    #[test]
    fn connecting_keeps_the_settings_of_the_user() {
        let folder = std::env::temp_dir().join(format!("orbit-claude-{}", std::process::id()));
        let path = folder.join("settings.json");
        assert_eq!(connect_at(&path, Some("a")), Err(Refused::NoProgram));
        std::fs::create_dir_all(&folder).unwrap();
        let read = || parse_json(&std::fs::read(&path).unwrap()).unwrap();

        // With no file yet.
        connect_at(&path, Some(r"C:\a.exe")).unwrap();
        assert_eq!(read().get("hooks").unwrap().list("Stop").len(), 1);
        connect_at(&path, None).unwrap();
        assert_eq!(read(), Json::Object(vec![]));

        let user = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"beep"}]}],"PreCompact":[]},"n":1.5}"#;
        std::fs::write(&path, user).unwrap();
        for exe in [r"C:\old.exe", r"C:\new.exe", r"C:\new.exe"] {
            connect_at(&path, Some(exe)).unwrap();
            let hooks = read().get("hooks").unwrap().clone();
            let stop = hooks.list("Stop");
            assert_eq!(stop.len(), 2, "never twice");
            assert_eq!(stop[0].list("hooks")[0].str("command"), Some("beep"));
            assert_eq!(stop[1].list("hooks")[0].str("command"), Some(exe));
        }
        let copy = std::fs::read(folder.join("settings.json.orbit-backup")).unwrap();
        assert_eq!(copy, user.as_bytes());
        connect_at(&path, None).unwrap();
        assert_eq!(read(), parse_json(user.as_bytes()).unwrap());

        // Not ours to repair.
        for odd in [
            "{ // note\n}",
            r#"{"hooks":[]}"#,
            "[]",
            r#"{"hooks":{"Stop":{}}}"#,
        ] {
            std::fs::write(&path, odd).unwrap();
            assert_eq!(
                connect_at(&path, Some("a")),
                Err(Refused::Unreadable),
                "{odd}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), odd.as_bytes());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_status_line_of_the_user_is_kept() {
        let folder = std::env::temp_dir().join(format!("orbit-status-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.json");
        let set = |command: Option<&str>| change_settings(&path, |old| with_status(old, command));
        let read = || std::fs::read_to_string(&path).unwrap();

        let own = r#"{"statusLine":{"type":"command","command":"mine"}}"#;
        std::fs::write(&path, own).unwrap();
        let command = status_command(r"C:\orbit\orbit-1.exe").unwrap();
        assert_eq!(command, "C:/orbit/orbit-1.exe --claude-limits");
        assert_eq!(set(Some(&command)), Err(Refused::OwnStatus));
        assert_eq!(set(None), Ok(()));
        assert_eq!(read(), own);

        let user = r#"{"model":"opus"}"#;
        std::fs::write(&path, user).unwrap();
        connect_at(&path, Some("a")).unwrap();
        for exe in ["C:/old.exe", "C:/new.exe"] {
            set(status_command(exe).as_deref()).unwrap();
        }
        assert!(read().contains("C:/new.exe --claude-limits") && !read().contains("old"));
        // Each switch only takes its own part away, and the copy is from before both.
        connect_at(&path, None).unwrap();
        assert!(read().contains("statusLine") && !read().contains("hooks"));
        set(None).unwrap();
        assert_eq!(parse_json(read().as_bytes()), parse_json(user.as_bytes()));
        let copy = std::fs::read_to_string(folder.join("settings.json.orbit-backup"));
        assert_eq!(copy.unwrap(), user);
        std::fs::remove_dir_all(folder).unwrap();

        for odd in [
            r"C:\a b\i.exe",
            "C:/$x/i.exe",
            "C:/a'b.exe",
            r"\\server\i.exe",
        ] {
            assert_eq!(status_command(odd), None);
        }
    }

    fn agent(name: &str, id: &str, open: bool) -> Agent {
        Agent {
            agent: name.into(),
            id: id.into(),
            folder: std::env::temp_dir().to_str().unwrap().into(),
            state: State::Done,
            message: String::new(),
            open,
            since: Instant::now(),
            steps: vec![],
            did: [false; 3],
        }
    }

    #[test]
    fn replies_are_only_sent_where_it_is_safe() {
        assert_eq!(
            reply_command(&agent("claude", "a-1", true)),
            Err(Refused::StillOpen)
        );
        for id in ["", "--dangerously-skip-permissions", "a b", "a&calc", "é"] {
            assert_eq!(
                reply_command(&agent("claude", id, false)),
                Err(Refused::NotOffered)
            );
        }
        assert_eq!(
            reply_command(&agent("aider", "a", false)),
            Err(Refused::NotOffered)
        );
        let a = agent("claude", "a-1", false);
        assert_eq!(reply_command(&a).unwrap().1.last(), Some(&"a-1"));
        for folder in [
            "",
            "a",
            r"\\server\share",
            "//server/share",
            "/no/such/folder",
        ] {
            assert_eq!(local_folder(folder), None);
        }
        let empty = Runner::default().reply(&a, " \n", |_| {});
        assert_eq!(empty, Err(Refused::Empty));
    }

    #[test]
    fn links_and_background_sessions() {
        assert_eq!(
            new_link("claude", r"C:\a b", "x&y=1\n").as_deref(),
            Some("claude-cli://open?cwd=C%3A%5Ca%20b&q=x%26y%3D1%0A")
        );
        assert_eq!(new_link("aider", "", ""), None);
        let list = br#"[{"sessionId":"s0","kind":"interactive"},{"sessionId":"s1","id":"7c5d"},{"sessionId":"s2","id":"--all"}]"#;
        assert_eq!(background_id(list, "s1").as_deref(), Some("7c5d"));
        assert_eq!(background_id(list, "s0"), None);
        assert_eq!(background_id(list, "s2"), None);
        assert_eq!(background_id(b"{}", "s1"), None);
    }
}
