use crate::harbor_peer::{self, RemoteScreen};
use finl_unicode::grapheme_clusters::Graphemes;
use mux::termwiztermtab::TermWizTerminal;
use std::time::{Duration, Instant};
use termwiz::cell::unicode_column_width;
use termwiz::input::{InputEvent, KeyCode, KeyEvent, Modifiers};
use termwiz::surface::{Change, CursorShape, Position};
use termwiz::terminal::Terminal;

const SCREEN_LINES: u32 = 80;
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// After sending text, refresh quickly for a moment so the echo and any
/// completion do not wait for the next regular refresh.
const SETTLE_INTERVAL: Duration = Duration::from_millis(150);
const SETTLE_PERIOD: Duration = Duration::from_secs(1);
/// Title, help or status, and a blank separator.
const HEADER_ROWS: usize = 3;

/// The remote pane as this overlay drives it.
trait RemotePane {
    fn send_text(&self, text: &str, submit: bool) -> anyhow::Result<()>;
    fn send_key(&self, key: &str) -> anyhow::Result<()>;
}

struct PeerPane {
    server_id: String,
    workspace_id: String,
}

impl RemotePane for PeerPane {
    fn send_text(&self, text: &str, submit: bool) -> anyhow::Result<()> {
        harbor_peer::send_instruction(&self.server_id, &self.workspace_id, text, submit)
    }

    fn send_key(&self, key: &str) -> anyhow::Result<()> {
        harbor_peer::send_key(&self.server_id, &self.workspace_id, key)
    }
}

/// Text already delivered to the remote pane but not yet visible in the
/// mirror. It is only drawn, never sent again.
struct SentText {
    text: String,
    at: Instant,
}

pub fn show(
    mut term: TermWizTerminal,
    server_id: String,
    workspace_id: String,
    host_label: String,
    activate: bool,
    errors: std::sync::mpsc::Receiver<&'static str>,
) -> anyhow::Result<()> {
    term.no_grab_mouse_in_raw_mode();
    // Creation already queues activation on the host. A second activation can spawn two tabs.
    if activate {
        let _ = harbor_peer::activate_workspace(&server_id, &workspace_id);
    }
    let pane = PeerPane {
        server_id,
        workspace_id,
    };
    let mut creation_error = None;
    let mut input = String::new();
    let mut sent: Option<SentText> = None;
    let mut settle_until: Option<Instant> = None;
    let mut screen = RemoteScreen::default();
    let mut status = String::new();
    // None requests an immediate refresh.
    let mut last_fetch: Option<Instant> = None;

    loop {
        if settle_until.map_or(false, |until| Instant::now() >= until) {
            settle_until = None;
        }
        let interval = if settle_until.is_some() {
            SETTLE_INTERVAL
        } else {
            REFRESH_INTERVAL
        };
        if last_fetch.map_or(true, |at| at.elapsed() >= interval) {
            match harbor_peer::fetch_screen(&pane.server_id, &pane.workspace_id, SCREEN_LINES) {
                Ok(latest) => {
                    if latest != screen {
                        sent = None;
                    }
                    screen = latest;
                    status.clear();
                }
                Err(_) => status = "Could not refresh the remote screen".to_string(),
            }
            last_fetch = Some(Instant::now());
        }
        if sent
            .as_ref()
            .map_or(false, |sent| sent.at.elapsed() >= SETTLE_PERIOD)
        {
            sent = None;
        }
        if let Ok(message) = errors.try_recv() {
            creation_error = Some(message);
        }
        let draft = match &sent {
            Some(sent) => format!("{}{input}", sent.text),
            None => input.clone(),
        };
        render(
            &mut term,
            &host_label,
            &screen,
            &draft,
            creation_error.unwrap_or(&status),
        )?;
        let wait = if settle_until.is_some() {
            SETTLE_INTERVAL
        } else {
            Duration::from_millis(200)
        };
        match term.poll_input(Some(wait)) {
            Ok(Some(InputEvent::Key(KeyEvent { key, modifiers }))) => {
                creation_error = None;
                match handle_key(&pane, key, modifiers, &mut input, &mut status) {
                    KeyResult::Exit => return Ok(()),
                    KeyResult::Sent(text) => {
                        sent = (!text.is_empty()).then(|| SentText {
                            text,
                            at: Instant::now(),
                        });
                        settle_until = Some(Instant::now() + SETTLE_PERIOD);
                        last_fetch = None;
                    }
                    KeyResult::Redraw => {}
                }
            }
            Ok(Some(InputEvent::Paste(text))) => {
                creation_error = None;
                input.push_str(&text);
            }
            Ok(Some(_)) | Ok(None) => {}
            Err(_) => return Ok(()),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum KeyResult {
    /// The remote pane received input, including this much of the draft.
    Sent(String),
    Redraw,
    Exit,
}

fn handle_key(
    pane: &impl RemotePane,
    key: KeyCode,
    modifiers: Modifiers,
    input: &mut String,
    status: &mut String,
) -> KeyResult {
    let send_key = |key: &str, status: &mut String| match pane.send_key(key) {
        Ok(()) => {
            status.clear();
            KeyResult::Sent(String::new())
        }
        Err(_) => {
            *status = "Could not send the key".to_string();
            KeyResult::Redraw
        }
    };
    if modifiers.contains(Modifiers::CTRL) && matches!(key, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        // A shell abandons the line being edited, and the draft is part of it.
        input.clear();
        return send_key("ctrl-c", status);
    }
    match key {
        KeyCode::Tab => {
            let key = if modifiers.contains(Modifiers::SHIFT) {
                "shift-tab"
            } else {
                "tab"
            };
            let draft = input.clone();
            match send_completion(
                input,
                |text| pane.send_text(text, false),
                || pane.send_key(key),
            ) {
                Ok(()) => {
                    status.clear();
                    KeyResult::Sent(draft)
                }
                Err(_) => {
                    *status = "Could not request remote completion".to_string();
                    KeyResult::Redraw
                }
            }
        }
        KeyCode::Escape if input.is_empty() => KeyResult::Exit,
        KeyCode::Escape => {
            input.clear();
            KeyResult::Redraw
        }
        KeyCode::Enter => {
            let text = std::mem::take(input);
            match pane.send_text(&text, true) {
                Ok(()) => {
                    status.clear();
                    KeyResult::Sent(text)
                }
                Err(_) => {
                    *status = "Could not send the instruction".to_string();
                    KeyResult::Redraw
                }
            }
        }
        // With no draft the line being edited is the remote one.
        KeyCode::Backspace | KeyCode::Delete if input.is_empty() => send_key("backspace", status),
        KeyCode::Backspace | KeyCode::Delete => {
            input.pop();
            KeyResult::Redraw
        }
        KeyCode::UpArrow if input.is_empty() => send_key("up", status),
        KeyCode::DownArrow if input.is_empty() => send_key("down", status),
        KeyCode::LeftArrow if input.is_empty() => send_key("left", status),
        KeyCode::RightArrow if input.is_empty() => send_key("right", status),
        KeyCode::Char(' ') if input.is_empty() => send_key("space", status),
        KeyCode::Char(ch) if modifiers == Modifiers::NONE || modifiers == Modifiers::SHIFT => {
            input.push(ch);
            KeyResult::Redraw
        }
        _ => KeyResult::Redraw,
    }
}

fn send_completion(
    input: &mut String,
    send_text: impl FnOnce(&str) -> anyhow::Result<()>,
    send_tab: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if !input.is_empty() {
        // The remote shell must see the partial command before handling Tab.
        send_text(input)?;
        input.clear();
    }
    send_tab()
}

/// The draft as one row of printable text. What is sent keeps the original.
fn printable(draft: &str) -> String {
    draft
        .replace("\r\n", "\n")
        .chars()
        .filter_map(|ch| match ch {
            '\n' | '\r' => Some('↵'),
            '\t' => Some(' '),
            ch if ch.is_control() => None,
            ch => Some(ch),
        })
        .collect()
}

/// Split at the last grapheme boundary that fits in `cols` cells, and report
/// the width of the first part.
fn split_at_col(text: &str, cols: usize) -> (&str, &str, usize) {
    let mut width = 0;
    let mut end = 0;
    for grapheme in Graphemes::new(text) {
        let next = width + unicode_column_width(grapheme, None);
        if next > cols {
            break;
        }
        width = next;
        end += grapheme.len();
    }
    (&text[..end], &text[end..], width)
}

fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut rest = text;
    loop {
        let (row, next, _) = split_at_col(rest, cols);
        rows.push(row.to_string());
        if next.is_empty() || row.is_empty() {
            return rows;
        }
        rest = next;
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Layout {
    /// Rows from the top of the area below the header.
    rows: Vec<String>,
    cursor: (usize, usize),
}

/// Place the mirror and the draft in a `cols` by `height` area. The draft goes
/// at the remote cursor when the host reports a visible one, and otherwise on
/// an instruction line at the bottom.
fn layout(screen: &RemoteScreen, draft: &str, cols: usize, height: usize) -> Layout {
    let draft = printable(draft);
    let clip = |line: &str| split_at_col(line, cols).0.to_string();
    let mut lines: Vec<&str> = screen.text.lines().collect();

    let Some(cursor) = screen.cursor.filter(|cursor| cursor.visible) else {
        let input_y = height.saturating_sub(2);
        let body = input_y.saturating_sub(1);
        let start = lines.len().saturating_sub(body);
        let mut rows: Vec<String> = lines[start..].iter().map(|line| clip(line)).collect();
        rows.resize(input_y, String::new());
        // Keep the end of a long draft in view, where typing happens.
        let mut tail = draft.as_str();
        while 2 + unicode_column_width(tail, None) >= cols {
            let first = Graphemes::new(tail).next().map_or(tail.len(), str::len);
            tail = &tail[first..];
        }
        rows.push(format!("> {tail}"));
        return Layout {
            rows,
            cursor: (2 + unicode_column_width(tail, None), input_y),
        };
    };

    // Trailing blank rows and cells are trimmed from the mirror, so the cursor
    // is often past the end of both.
    if lines.len() <= cursor.row {
        lines.resize(cursor.row + 1, "");
    }
    let (before, after, width) = split_at_col(lines[cursor.row], cursor.col);
    let mut typed = before.to_string();
    typed.extend(std::iter::repeat(' ').take(cursor.col - width));
    typed.push_str(&draft);

    let mut rows: Vec<String> = lines[..cursor.row].iter().map(|line| clip(line)).collect();
    let typed_rows = wrap(&typed, cols);
    let mut cursor_y = rows.len() + typed_rows.len() - 1;
    let mut cursor_x = unicode_column_width(typed_rows.last().map_or("", String::as_str), None);
    rows.extend(wrap(&format!("{typed}{after}"), cols));
    if cursor_x >= cols {
        cursor_x = 0;
        cursor_y += 1;
        if after.is_empty() {
            rows.push(String::new());
        }
    }
    rows.extend(lines[cursor.row + 1..].iter().map(|line| clip(line)));

    let start = rows.len().saturating_sub(height).min(cursor_y);
    let rows: Vec<String> = rows.into_iter().skip(start).take(height).collect();
    Layout {
        rows,
        cursor: (cursor_x, cursor_y - start),
    }
}

fn render(
    term: &mut TermWizTerminal,
    host_label: &str,
    screen: &RemoteScreen,
    draft: &str,
    status: &str,
) -> anyhow::Result<()> {
    let size = term.get_screen_size()?;
    let cols = size.cols.max(20);
    let rows = size.rows.max(6);
    let help = if status.is_empty() {
        "Esc closes. Enter sends. Tab completes in the remote pane.".to_string()
    } else {
        format!("! {status}")
    };
    let layout = layout(screen, draft, cols, rows - HEADER_ROWS);

    let move_to = |x: usize, y: usize| Change::CursorPosition {
        x: Position::Absolute(x),
        y: Position::Absolute(y),
    };
    let mut changes = vec![Change::ClearScreen(Default::default())];
    let header = [format!("Remote: {host_label}"), help];
    for (y, row) in header.iter().enumerate() {
        changes.push(move_to(0, y));
        changes.push(Change::Text(split_at_col(row, cols).0.to_string()));
    }
    for (y, row) in layout.rows.into_iter().enumerate() {
        changes.push(move_to(0, HEADER_ROWS + y));
        changes.push(Change::Text(row));
    }
    let (x, y) = layout.cursor;
    changes.push(move_to(x, HEADER_ROWS + y));
    changes.push(Change::CursorShape(CursorShape::BlinkingBar));
    term.render(&changes)?;
    term.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harbor_peer::RemoteCursor;
    use std::cell::RefCell;

    fn screen(text: &str, row: usize, col: usize) -> RemoteScreen {
        RemoteScreen {
            text: text.to_string(),
            cursor: Some(RemoteCursor {
                row,
                col,
                visible: true,
            }),
        }
    }

    #[test]
    fn draft_appears_at_the_remote_cursor_after_a_trimmed_prompt() {
        let layout = layout(&screen("done\n%", 1, 2), "cd 日本", 40, 10);
        assert_eq!(layout.rows, ["done", "% cd 日本"]);
        assert_eq!(layout.cursor, (9, 1));
    }

    #[test]
    fn draft_position_counts_cells_not_characters() {
        let layout = layout(&screen("日本% tail", 0, 6), "x", 40, 10);
        assert_eq!(layout.rows, ["日本% xtail"]);
        assert_eq!(layout.cursor, (7, 0));
    }

    #[test]
    fn cursor_below_the_text_keeps_its_row() {
        let layout = layout(&screen("a", 3, 0), "b", 40, 10);
        assert_eq!(layout.rows, ["a", "", "", "b"]);
        assert_eq!(layout.cursor, (1, 3));
    }

    #[test]
    fn long_draft_wraps_without_splitting_wide_characters() {
        let layout = layout(&screen("%", 0, 2), "日本語", 7, 10);
        assert_eq!(layout.rows, ["% 日本", "語"]);
        assert_eq!(layout.cursor, (2, 1));
    }

    #[test]
    fn cursor_moves_to_the_next_row_when_the_draft_fills_one() {
        let end = layout(&screen("%", 0, 2), "abc", 5, 10);
        assert_eq!((end.rows.len(), end.cursor), (2, (0, 1)));
        let middle = layout(&screen("% z", 0, 2), "abc", 5, 10);
        assert_eq!(middle.rows, ["% abc", "z"]);
        assert_eq!(middle.cursor, (0, 1));
    }

    #[test]
    fn cursor_stays_visible_when_the_remote_screen_is_taller() {
        let text = (0..50)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let bottom = layout(&screen(&text, 49, 2), "x", 40, 10);
        assert_eq!((bottom.rows.len(), bottom.cursor), (10, (3, 9)));
        assert_eq!(bottom.rows[9], "49x");
        let middle = layout(&screen(&text, 20, 2), "x", 40, 10);
        assert_eq!((middle.rows[0].as_str(), middle.cursor), ("20x", (3, 0)));
    }

    #[test]
    fn missing_or_hidden_cursor_keeps_the_bottom_instruction_line() {
        let mut hidden = screen("one\ntwo", 1, 3);
        hidden.cursor.as_mut().unwrap().visible = false;
        let old_host = RemoteScreen {
            text: "one\ntwo".to_string(),
            cursor: None,
        };
        for screen in [hidden, old_host] {
            let layout = layout(&screen, "日本", 40, 10);
            assert_eq!(layout.rows[..2], ["one", "two"]);
            assert_eq!(layout.rows[8], "> 日本");
            assert_eq!(layout.cursor, (6, 8));
        }
    }

    #[test]
    fn bottom_instruction_line_shows_the_end_of_a_long_draft() {
        let layout = layout(&RemoteScreen::default(), "abcdefghij", 8, 5);
        assert_eq!(layout.rows[3], "> fghij");
        assert_eq!(layout.cursor, (7, 3));
    }

    #[test]
    fn pasted_control_characters_are_drawn_on_one_row() {
        assert_eq!(printable("a\r\nb\nc\td\u{1b}"), "a↵b↵c d");
    }

    #[derive(Default)]
    struct FakePane {
        events: RefCell<Vec<String>>,
    }

    impl RemotePane for FakePane {
        fn send_text(&self, text: &str, submit: bool) -> anyhow::Result<()> {
            self.events
                .borrow_mut()
                .push(format!("text {text} {submit}"));
            Ok(())
        }

        fn send_key(&self, key: &str) -> anyhow::Result<()> {
            self.events.borrow_mut().push(format!("key {key}"));
            Ok(())
        }
    }

    fn press(pane: &FakePane, key: KeyCode, modifiers: Modifiers, input: &mut String) -> KeyResult {
        handle_key(pane, key, modifiers, input, &mut String::new())
    }

    #[test]
    fn editing_keys_reach_the_remote_line_only_without_a_draft() {
        let keys = [
            (KeyCode::Backspace, "key backspace"),
            (KeyCode::UpArrow, "key up"),
            (KeyCode::DownArrow, "key down"),
            (KeyCode::LeftArrow, "key left"),
            (KeyCode::RightArrow, "key right"),
        ];
        for (key, event) in keys {
            let pane = FakePane::default();
            let result = press(&pane, key, Modifiers::NONE, &mut String::new());
            assert_eq!(result, KeyResult::Sent(String::new()));
            assert_eq!(pane.events.into_inner(), [event]);

            let pane = FakePane::default();
            let result = press(&pane, key, Modifiers::NONE, &mut "ab".to_string());
            assert_eq!(result, KeyResult::Redraw);
            assert!(pane.events.into_inner().is_empty());
        }
    }

    #[test]
    fn typing_after_completion_sends_only_the_addition() {
        let pane = FakePane::default();
        let mut input = "cd Doc".to_string();
        let result = press(&pane, KeyCode::Tab, Modifiers::NONE, &mut input);
        assert_eq!(result, KeyResult::Sent("cd Doc".to_string()));
        press(&pane, KeyCode::Char('x'), Modifiers::NONE, &mut input);
        press(&pane, KeyCode::Enter, Modifiers::NONE, &mut input);
        assert_eq!(
            pane.events.into_inner(),
            ["text cd Doc false", "key tab", "text x true"]
        );
    }

    #[test]
    fn ctrl_c_discards_the_draft() {
        let pane = FakePane::default();
        let mut input = "draft".to_string();
        let result = press(&pane, KeyCode::Char('C'), Modifiers::CTRL, &mut input);
        assert_eq!(result, KeyResult::Sent(String::new()));
        assert!(input.is_empty());
        assert_eq!(pane.events.into_inner(), ["key ctrl-c"]);
    }

    #[test]
    fn completion_sends_the_draft_before_tab_and_only_once() {
        let events = RefCell::new(Vec::new());
        let send_text = |text: &str| {
            events.borrow_mut().push(text.to_owned());
            Ok(())
        };
        let send_tab = || {
            events.borrow_mut().push("tab".to_string());
            Ok(())
        };
        let mut input = "cd 日本".to_string();
        send_completion(&mut input, send_text, send_tab).unwrap();
        send_completion(&mut input, send_text, send_tab).unwrap();
        assert_eq!(events.into_inner(), ["cd 日本", "tab", "tab"]);
        assert!(input.is_empty());
    }

    #[test]
    fn completion_preserves_an_unsent_draft_when_text_delivery_fails() {
        let mut input = "cd Dir".to_string();
        let result = send_completion(
            &mut input,
            |_| anyhow::bail!("text delivery failed"),
            || panic!("Tab must wait for text delivery"),
        );
        assert!(result.is_err());
        assert_eq!(input, "cd Dir");
    }

    #[test]
    fn completion_does_not_resend_delivered_text_when_tab_fails() {
        let mut input = "cd Dir".to_string();
        let result = send_completion(&mut input, |_| Ok(()), || anyhow::bail!("Tab failed"));
        assert!(result.is_err());
        assert!(input.is_empty());
    }
}
