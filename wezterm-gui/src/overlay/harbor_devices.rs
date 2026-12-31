//! The list of devices that paired with this computer, and their removal.
//!
//! Only this window removes a pairing. The bridge and MCP have no equivalent,
//! so a paired device cannot revoke another one.

use crate::harbor_mobile::{paired_devices, remove_paired_devices, PairedDevice};
use crate::overlay::confirm::run_confirmation;
use chrono::TimeZone;
use mux::termwiztermtab::TermWizTerminal;
use std::convert::TryFrom;
use termwiz::cell::{unicode_column_width, AttributeChange};
use termwiz::color::ColorAttribute;
use termwiz::input::{InputEvent, KeyCode, KeyEvent, Modifiers, MouseButtons, MouseEvent};
use termwiz::surface::{Change, CursorVisibility, Position};
use termwiz::terminal::Terminal;
use termwiz_funcs::truncate_right;

/// Title, filter, column names above the rows; key help below them.
const HEADER_ROWS: usize = 3;
const FOOTER_ROWS: usize = 2;
const NAME_WIDTH: usize = 26;
const DATE_WIDTH: usize = 16;

#[derive(Default)]
struct DeviceList {
    devices: Vec<PairedDevice>,
    filter: String,
    active: usize,
    top: usize,
    status: String,
}

impl DeviceList {
    fn reload(&mut self) {
        self.devices = paired_devices();
        self.active = self.active.min(self.visible().len().saturating_sub(1));
    }

    fn visible(&self) -> Vec<&PairedDevice> {
        let filter = self.filter.to_lowercase();
        self.devices
            .iter()
            .filter(|device| device.name.to_lowercase().contains(&filter))
            .collect()
    }

    fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.active = 0;
        self.top = 0;
    }

    fn move_by(&mut self, delta: isize) {
        let last = self.visible().len().saturating_sub(1);
        self.active = self.active.saturating_add_signed(delta).min(last);
    }

    fn scroll_to_active(&mut self, rows: usize) {
        let rows = rows.max(1);
        if self.active < self.top {
            self.top = self.active;
        } else if self.active >= self.top + rows {
            self.top = self.active + 1 - rows;
        }
    }

    /// The device drawn on a screen line, if that line holds one.
    fn index_at(&self, line: usize, rows: usize) -> Option<usize> {
        let row = line.checked_sub(HEADER_ROWS).filter(|row| *row < rows)?;
        Some(self.top + row).filter(|index| *index < self.visible().len())
    }
}

/// Pairings that a newer one with the same name has probably replaced. A device
/// that has been seen, or that holds Full Access, is never swept up here.
fn superseded<'a>(devices: &'a [PairedDevice], chosen: &PairedDevice) -> Vec<&'a PairedDevice> {
    devices
        .iter()
        .filter(|device| {
            device.key != chosen.key
                && device.name == chosen.name
                && device.created_at <= chosen.created_at
                && device.last_used.is_none()
                && !device.full_access
        })
        .collect()
}

fn date(unix: u64) -> String {
    i64::try_from(unix)
        .ok()
        .and_then(|unix| chrono::Local.timestamp_opt(unix, 0).single())
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "Unknown".into())
}

fn last_used(device: &PairedDevice) -> String {
    device
        .last_used
        .map(date)
        .unwrap_or_else(|| "Not recorded".into())
}

fn pad(text: &str, width: usize) -> String {
    let text = truncate_right(text, width);
    let fill = width.saturating_sub(unicode_column_width(&text, None));
    format!("{text}{}", " ".repeat(fill))
}

fn columns(name: &str, paired: &str, used: &str, route: &str, access: &str) -> String {
    format!(
        "{}  {}  {}  {}  {access}",
        pad(name, NAME_WIDTH),
        pad(paired, DATE_WIDTH),
        pad(used, DATE_WIDTH),
        pad(route, 9),
    )
}

fn device_row(device: &PairedDevice) -> String {
    columns(
        &device.name,
        &date(device.created_at),
        &last_used(device),
        if device.tailscale {
            "Tailscale"
        } else {
            "Code"
        },
        if device.full_access {
            "Full Access"
        } else if device.legacy {
            "Old sign-in"
        } else {
            ""
        },
    )
}

fn count(devices: usize) -> String {
    if devices == 1 {
        "1 pairing".into()
    } else {
        format!("{devices} pairings")
    }
}

fn render(
    term: &mut TermWizTerminal,
    header: &[String],
    rows: &[String],
    active: Option<usize>,
    footer: &[String],
) -> anyhow::Result<()> {
    let size = term.get_screen_size()?;
    // Leave the last column free so a full row never wraps.
    let width = size.cols.saturating_sub(1).max(1);
    let mut changes = vec![
        Change::ClearScreen(ColorAttribute::Default),
        Change::CursorVisibility(CursorVisibility::Hidden),
    ];
    let mut line_at = |y: usize, text: &str, reverse: bool| {
        if y >= size.rows {
            return;
        }
        changes.push(Change::CursorPosition {
            x: Position::Absolute(0),
            y: Position::Absolute(y),
        });
        changes.push(AttributeChange::Reverse(reverse).into());
        changes.push(Change::Text(if reverse {
            pad(text, width)
        } else {
            truncate_right(text, width)
        }));
        changes.push(AttributeChange::Reverse(false).into());
    };
    for (y, text) in header.iter().enumerate() {
        line_at(y, text, false);
    }
    for (index, text) in rows.iter().enumerate() {
        line_at(header.len() + index, text, active == Some(index));
    }
    let bottom = size.rows.saturating_sub(footer.len());
    for (index, text) in footer.iter().enumerate() {
        line_at(bottom + index, text, false);
    }
    term.render(&changes)?;
    term.flush()?;
    Ok(())
}

fn list_rows(term: &mut TermWizTerminal) -> anyhow::Result<usize> {
    Ok(term
        .get_screen_size()?
        .rows
        .saturating_sub(HEADER_ROWS + FOOTER_ROWS)
        .max(1))
}

fn render_list(term: &mut TermWizTerminal, list: &mut DeviceList) -> anyhow::Result<()> {
    let height = list_rows(term)?;
    list.scroll_to_active(height);
    let visible = list.visible();
    let rows: Vec<String> = if visible.is_empty() {
        vec!["No paired devices to show.".into()]
    } else {
        visible
            .iter()
            .skip(list.top)
            .take(height)
            .map(|device| device_row(device))
            .collect()
    };
    let active = (!visible.is_empty()).then(|| list.active - list.top);
    render(
        term,
        &[
            format!(
                "Paired Devices — {} can use this computer",
                count(list.devices.len())
            ),
            format!("Filter: {}", list.filter),
            columns("Name", "Paired", "Last used", "Route", "Access"),
        ],
        &rows,
        active,
        &[
            list.status.clone(),
            "Type to filter. Up/Down to choose, Enter to remove, Esc to close.".into(),
        ],
    )
}

pub fn show(mut term: TermWizTerminal) -> anyhow::Result<()> {
    term.set_raw_mode()?;
    let mut list = DeviceList::default();
    list.reload();
    render_list(&mut term, &mut list)?;
    while let Some(event) = term.poll_input(None)? {
        let mut open = false;
        match event {
            InputEvent::Key(KeyEvent { key, modifiers }) => match key {
                KeyCode::Escape => return Ok(()),
                KeyCode::Char('c' | 'C' | 'g' | 'G') if modifiers.contains(Modifiers::CTRL) => {
                    return Ok(())
                }
                KeyCode::UpArrow => list.move_by(-1),
                KeyCode::DownArrow => list.move_by(1),
                KeyCode::PageUp => list.move_by(-(list_rows(&mut term)? as isize)),
                KeyCode::PageDown => list.move_by(list_rows(&mut term)? as isize),
                KeyCode::Enter => open = true,
                KeyCode::Backspace => {
                    let mut filter = list.filter.clone();
                    filter.pop();
                    list.set_filter(filter);
                }
                KeyCode::Char(c)
                    if !c.is_control()
                        && !modifiers
                            .intersects(Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER) =>
                {
                    let filter = format!("{}{c}", list.filter);
                    list.set_filter(filter);
                }
                _ => {}
            },
            // Text confirmed in an input method arrives as a paste.
            InputEvent::Paste(text) => {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                let filter = format!("{}{text}", list.filter);
                list.set_filter(filter);
            }
            InputEvent::Mouse(MouseEvent {
                y, mouse_buttons, ..
            }) => {
                if mouse_buttons.contains(MouseButtons::VERT_WHEEL) {
                    let up = mouse_buttons.contains(MouseButtons::WHEEL_POSITIVE);
                    list.move_by(if up { -1 } else { 1 });
                } else if mouse_buttons == MouseButtons::LEFT {
                    if let Some(index) = list.index_at(y as usize, list_rows(&mut term)?) {
                        list.active = index;
                        open = true;
                    }
                }
            }
            _ => {}
        }
        if open {
            let chosen = list.visible().get(list.active).copied().cloned();
            if let Some(device) = chosen {
                if let Some(status) = remove_dialog(&mut term, &list.devices, &device)? {
                    list.status = status;
                }
                list.reload();
            }
        }
        render_list(&mut term, &mut list)?;
    }
    Ok(())
}

/// Offer the removals that apply to one device, then ask before doing it.
/// Returns the line that reports the outcome, or `None` if nothing was removed.
fn remove_dialog(
    term: &mut TermWizTerminal,
    devices: &[PairedDevice],
    device: &PairedDevice,
) -> anyhow::Result<Option<String>> {
    let older: Vec<String> = superseded(devices, device)
        .iter()
        .map(|device| device.key.clone())
        .collect();
    let name = truncate_right(&device.name, NAME_WIDTH);
    let mut choices = vec!["Back".to_string(), "Remove this pairing".to_string()];
    if !older.is_empty() {
        choices.push(format!(
            "Remove {} older than this one with the same name and no recorded use",
            count(older.len())
        ));
    }
    let header = [
        device_row(device),
        String::new(),
        "Choose what to do:".to_string(),
    ];
    let mut active = 0;
    loop {
        render(
            term,
            &header,
            &choices,
            Some(active),
            &["Up/Down to choose, Enter to continue, Esc to go back.".into()],
        )?;
        match term.poll_input(None)? {
            None => return Ok(None),
            Some(InputEvent::Key(KeyEvent { key, .. })) => match key {
                KeyCode::Escape => return Ok(None),
                KeyCode::UpArrow => active = active.saturating_sub(1),
                KeyCode::DownArrow => active = (active + 1).min(choices.len() - 1),
                KeyCode::Enter => break,
                _ => {}
            },
            Some(InputEvent::Mouse(MouseEvent {
                y,
                mouse_buttons: MouseButtons::LEFT,
                ..
            })) => {
                if let Some(index) = (y as usize)
                    .checked_sub(header.len())
                    .filter(|index| *index < choices.len())
                {
                    active = index;
                    break;
                }
            }
            _ => {}
        }
    }
    let (keys, question) = match active {
        1 => (
            vec![device.key.clone()],
            format!(
                "Remove the pairing of {name} from {}? It stops working at once, and the \
                 device has to pair again to come back.",
                date(device.created_at)
            ),
        ),
        2 => {
            let question = format!(
                "Remove {} named {name}? Use is recorded only since this feature was \
                 installed, so one that has not connected since then may still be needed. \
                 They stop working at once.",
                count(older.len())
            );
            (older, question)
        }
        _ => return Ok(None),
    };
    if !run_confirmation(&question, term)? {
        return Ok(None);
    }
    let bulk = active == 2;
    Ok(Some(match remove_paired_devices(&keys, bulk) {
        Ok(removed) => format!("Removed {}.", count(removed)),
        Err(err) => {
            log::error!("saving paired devices: {err:#}");
            "Removed for now, but saving failed: it may return after a restart.".into()
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(key: &str, name: &str, created_at: u64) -> PairedDevice {
        PairedDevice {
            key: key.into(),
            name: name.into(),
            created_at,
            last_used: None,
            tailscale: false,
            legacy: false,
            full_access: false,
        }
    }

    #[test]
    fn harbor_devices_keep_columns_aligned_with_double_width_names() {
        let used_column = |name: &str| {
            let row = device_row(&device("a", name, 1));
            let at = row.find("Not recorded").unwrap();
            unicode_column_width(&row[..at], None)
        };
        let expected = used_column("Phone");
        assert_eq!(used_column("作業用の電話"), expected);
        assert_eq!(
            used_column("とても長い名前の端末なので途中で切れるはず"),
            expected
        );
    }

    #[test]
    fn harbor_devices_offer_only_older_unused_namesakes_for_bulk_removal() {
        let chosen = device("chosen", "Phone", 100);
        let mut used = device("used", "Phone", 10);
        used.last_used = Some(150);
        let mut trusted = device("trusted", "Phone", 10);
        trusted.full_access = true;
        let devices = [
            device("older", "Phone", 50),
            device("same-minute", "Phone", 100),
            device("newer", "Phone", 101),
            device("other", "Tablet", 1),
            used,
            trusted,
            chosen.clone(),
        ];
        let keys: Vec<_> = superseded(&devices, &chosen)
            .iter()
            .map(|device| device.key.as_str())
            .collect();
        assert_eq!(keys, ["older", "same-minute"]);
    }

    #[test]
    fn harbor_devices_filter_and_scroll_keep_the_choice_on_screen() {
        let mut list = DeviceList {
            devices: (0..10)
                .map(|n| device(&n.to_string(), if n < 8 { "Phone" } else { "電話" }, n))
                .collect(),
            ..Default::default()
        };
        list.move_by(-1);
        assert_eq!(list.active, 0);
        list.move_by(20);
        list.scroll_to_active(4);
        assert_eq!((list.active, list.top), (9, 6));
        assert_eq!(list.index_at(HEADER_ROWS, 4), Some(6));
        assert_eq!(list.index_at(HEADER_ROWS + 4, 4), None);
        assert_eq!(list.index_at(0, 4), None);

        list.set_filter("PHONE".into());
        assert_eq!((list.visible().len(), list.active, list.top), (8, 0, 0));
        list.set_filter("電".into());
        assert_eq!(list.visible().len(), 2);
        assert_eq!(list.index_at(HEADER_ROWS + 2, 4), None);
        list.set_filter("none".into());
        list.move_by(1);
        assert_eq!(list.active, 0);
    }
}
