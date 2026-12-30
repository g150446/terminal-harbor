use crate::harbor_peer;
use mux::termwiztermtab::TermWizTerminal;
use std::time::{Duration, Instant};
use termwiz::input::{InputEvent, KeyCode, KeyEvent, Modifiers};
use termwiz::surface::{Change, CursorShape, Position};
use termwiz::terminal::Terminal;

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
    let mut creation_error = None;
    let mut input = String::new();
    let mut screen = String::new();
    let mut status = String::new();
    let mut last_fetch = Instant::now()
        .checked_sub(Duration::from_secs(2))
        .unwrap_or_else(Instant::now);

    loop {
        if last_fetch.elapsed() >= Duration::from_secs(1) {
            match harbor_peer::fetch_screen(&server_id, &workspace_id, 80) {
                Ok(text) => {
                    screen = text;
                    status.clear();
                }
                Err(_) => status = "Could not refresh the remote screen".to_string(),
            }
            last_fetch = Instant::now();
        }
        if let Ok(message) = errors.try_recv() {
            creation_error = Some(message);
        }
        render(
            &mut term,
            &host_label,
            &screen,
            &input,
            creation_error.unwrap_or(&status),
        )?;
        match term.poll_input(Some(Duration::from_millis(200))) {
            Ok(Some(InputEvent::Key(KeyEvent { key, modifiers }))) => {
                creation_error = None;
                match handle_key(
                    &server_id,
                    &workspace_id,
                    key,
                    modifiers,
                    &mut input,
                    &mut status,
                )? {
                    KeyResult::Exit => return Ok(()),
                    KeyResult::Continue => {
                        last_fetch = Instant::now()
                            .checked_sub(Duration::from_secs(2))
                            .unwrap_or_else(Instant::now);
                    }
                    KeyResult::Redraw => {}
                }
            }
            Ok(Some(_)) | Ok(None) => {}
            Err(_) => return Ok(()),
        }
    }
}

enum KeyResult {
    Continue,
    Redraw,
    Exit,
}

fn handle_key(
    server_id: &str,
    workspace_id: &str,
    key: KeyCode,
    modifiers: Modifiers,
    input: &mut String,
    status: &mut String,
) -> anyhow::Result<KeyResult> {
    let send_key = |key: &str, status: &mut String| {
        match harbor_peer::send_key(server_id, workspace_id, key) {
            Ok(()) => status.clear(),
            Err(_) => *status = "Could not send the key".to_string(),
        }
        KeyResult::Continue
    };
    if modifiers.contains(Modifiers::CTRL) && matches!(key, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        return Ok(send_key("ctrl-c", status));
    }
    if matches!(key, KeyCode::Tab) {
        let key = if modifiers.contains(Modifiers::SHIFT) {
            "shift-tab"
        } else {
            "tab"
        };
        let result = send_completion(
            input,
            |text| harbor_peer::send_instruction(server_id, workspace_id, text, false),
            || harbor_peer::send_key(server_id, workspace_id, key),
        );
        return Ok(match result {
            Ok(()) => {
                status.clear();
                KeyResult::Continue
            }
            Err(_) => {
                *status = "Could not request remote completion".to_string();
                KeyResult::Redraw
            }
        });
    }
    Ok(match key {
        KeyCode::Escape if input.is_empty() => KeyResult::Exit,
        KeyCode::Escape => {
            input.clear();
            KeyResult::Redraw
        }
        KeyCode::Enter => {
            let text = std::mem::take(input);
            match harbor_peer::send_instruction(server_id, workspace_id, &text, true) {
                Ok(()) => status.clear(),
                Err(_) => *status = "Could not send the instruction".to_string(),
            }
            KeyResult::Continue
        }
        KeyCode::Backspace | KeyCode::Delete => {
            input.pop();
            KeyResult::Redraw
        }
        KeyCode::UpArrow => send_key("up", status),
        KeyCode::DownArrow => send_key("down", status),
        KeyCode::Char(' ') if input.is_empty() => send_key("space", status),
        KeyCode::Char(ch) if modifiers == Modifiers::NONE || modifiers == Modifiers::SHIFT => {
            input.push(ch);
            KeyResult::Redraw
        }
        _ => KeyResult::Redraw,
    })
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

fn render(
    term: &mut TermWizTerminal,
    host_label: &str,
    screen: &str,
    input: &str,
    status: &str,
) -> anyhow::Result<()> {
    let size = term.get_screen_size()?;
    let cols = size.cols.max(20);
    let rows = size.rows.max(6);
    let mut changes = vec![
        Change::ClearScreen(Default::default()),
        Change::CursorPosition {
            x: Position::Absolute(0),
            y: Position::Absolute(0),
        },
        Change::Text(format!("Remote: {host_label}\r\n")),
        Change::Text("Esc closes. Enter sends. Tab completes in the remote pane.\r\n\r\n".into()),
    ];
    let header_rows = 4usize;
    let input_rows = 2usize;
    let body_rows = rows.saturating_sub(header_rows + input_rows).max(1);
    let lines: Vec<&str> = screen.lines().collect();
    let start = lines.len().saturating_sub(body_rows);
    for line in &lines[start..] {
        let mut clipped = line.chars().take(cols).collect::<String>();
        if clipped.len() < line.len() {
            // already truncated by chars
        }
        clipped.push_str("\r\n");
        changes.push(Change::Text(clipped));
    }
    let input_y = rows.saturating_sub(2);
    changes.push(Change::CursorPosition {
        x: Position::Absolute(0),
        y: Position::Absolute(input_y),
    });
    let prompt = if status.is_empty() {
        format!("> {input}")
    } else {
        format!("! {status}")
    };
    changes.push(Change::Text(prompt.chars().take(cols).collect()));
    changes.push(Change::CursorPosition {
        x: Position::Absolute((2 + input.chars().count()).min(cols.saturating_sub(1))),
        y: Position::Absolute(input_y),
    });
    changes.push(Change::CursorShape(CursorShape::BlinkingBar));
    term.render(&changes)?;
    term.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::send_completion;
    use std::cell::RefCell;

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
