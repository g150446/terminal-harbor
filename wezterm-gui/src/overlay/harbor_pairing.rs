use crate::harbor_peer;
use mux::termwiztermtab::TermWizTerminal;
use parking_lot::Mutex;
use std::time::Duration;
use termwiz::cell::unicode_column_width;
use termwiz::input::{InputEvent, KeyCode, KeyEvent, Modifiers};
use termwiz::lineedit::{Action, BasicHistory, History, LineEditor, LineEditorHost, OutputElement};
use termwiz::surface::{Change, CursorVisibility, Position};
use termwiz::terminal::Terminal;

static PAIRING: Mutex<()> = Mutex::new(());

const TITLE: &str = "Pair Another Harbor via Tailscale";
const INPUT_HELP: &str =
    "Type or paste a Tailscale name, IP address, or pair URI.\nEnter to pair. Esc to cancel.";
const PAIRED: &str =
    "Paired another Harbor. Its workspaces appear in the sidebar.\nPress Enter or Esc to close.";

#[derive(Default)]
struct PairingInput {
    history: BasicHistory,
}

impl LineEditorHost for PairingInput {
    fn history(&mut self) -> &mut dyn History {
        &mut self.history
    }

    fn highlight_line(&self, line: &str, cursor: usize) -> (Vec<OutputElement>, usize) {
        let cursor_column = unicode_column_width(&line[..cursor], None);
        let display = if line.trim_start().starts_with("harbor://") {
            "*".repeat(unicode_column_width(line, None))
        } else {
            line.to_owned()
        };
        (vec![OutputElement::Text(display)], cursor_column)
    }

    fn resolve_action(&mut self, event: &InputEvent, _: &mut LineEditor<'_>) -> Option<Action> {
        match event {
            InputEvent::Key(KeyEvent {
                key: KeyCode::Escape,
                ..
            }) => Some(Action::Cancel),
            // The line editor's search prompt echoes its search string directly.
            InputEvent::Key(KeyEvent {
                key: KeyCode::Char('R' | 'S'),
                modifiers: Modifiers::CTRL,
            }) => Some(Action::NoAction),
            InputEvent::Paste(text) => Some(Action::InsertText(
                1,
                text.trim().replace(char::is_control, " "),
            )),
            _ => None,
        }
    }
}

pub fn show(mut term: TermWizTerminal) -> anyhow::Result<()> {
    term.no_grab_mouse_in_raw_mode();
    let mut status = "";
    loop {
        render(&mut term, status, INPUT_HELP, CursorVisibility::Visible)?;
        let mut editor = LineEditor::new(&mut term);
        editor.set_prompt("Device: ");
        let Some(input) = editor.read_line(&mut PairingInput::default())? else {
            return Ok(());
        };
        let input = input.trim();
        if input.is_empty() || input.contains(char::is_whitespace) {
            status = "Enter a single Tailscale device name, IP address, or pair URI.";
            continue;
        }

        let Some(attempt) = PAIRING.try_lock() else {
            status = "Another pairing is in progress. Try again when it finishes.";
            continue;
        };
        render(&mut term, "Pairing…", "", CursorVisibility::Hidden)?;
        let result = harbor_peer::pair_from_text(input);
        drop(attempt);

        // Discard keys pressed while the request ran so they cannot submit
        // another attempt or dismiss the result before it is visible.
        while term.poll_input(Some(Duration::ZERO))?.is_some() {}
        if result.is_ok() {
            return show_success(&mut term);
        }

        status = if input.starts_with("harbor://pair") {
            "Pairing failed. Copy a fresh pair URI from the other Harbor and try again."
        } else {
            "Pairing failed. Check the device name, Tailscale connectivity, and Tailscale Auto-Pair on the other Harbor."
        };
    }
}

fn show_success(term: &mut TermWizTerminal) -> anyhow::Result<()> {
    render(term, PAIRED, "", CursorVisibility::Hidden)?;
    while let Some(event) = term.poll_input(None)? {
        match event {
            InputEvent::Key(KeyEvent {
                key: KeyCode::Enter | KeyCode::Escape,
                ..
            }) => break,
            InputEvent::Resized { .. } => render(term, PAIRED, "", CursorVisibility::Hidden)?,
            _ => {}
        }
    }
    Ok(())
}

fn render(
    term: &mut TermWizTerminal,
    status: &str,
    help: &str,
    cursor: CursorVisibility,
) -> anyhow::Result<()> {
    let cols = term.get_screen_size()?.cols.max(1);
    let mut changes = vec![
        Change::ClearScreen(Default::default()),
        Change::CursorPosition {
            x: Position::Absolute(0),
            y: Position::Absolute(0),
        },
        Change::CursorVisibility(cursor),
    ];
    for line in [TITLE, status, help].iter().filter(|line| !line.is_empty()) {
        let wrapped = textwrap::fill(line, cols).replace('\n', "\r\n");
        changes.push(Change::Text(format!("{wrapped}\r\n")));
    }
    term.render(&changes)?;
    term.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harbor_pairing_masks_uri_with_double_width_text() {
        let input = "  harbor://pair?token=秘密";
        let (display, cursor) = PairingInput::default().highlight_line(input, input.len());
        assert_eq!(cursor, unicode_column_width(input, None));
        assert!(
            matches!(display.as_slice(), [OutputElement::Text(text)] if text == &"*".repeat(cursor))
        );
    }

    #[test]
    fn harbor_pairing_shows_device_name() {
        let input = "example.tailnet-abc123.ts.net";
        let (display, cursor) = PairingInput::default().highlight_line(input, 7);
        assert_eq!(cursor, 7);
        assert!(matches!(display.as_slice(), [OutputElement::Text(text)] if text == input));
    }
}
