//! Rendering for the wired connection view and its editor overlays.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Cell, Clear, Padding, Paragraph, Row, Table, TableState,
    },
};

use crate::config::Config;

use super::{ConnectionEditor, WiredModal, WiredPrompt};

/// Draws the wired connection list and whichever overlay is active.
pub fn render_modal(frame: &mut Frame, modal: &mut WiredModal, config: &Config) {
    let area = frame.area();
    frame.render_widget(
        Block::default()
            .borders(Borders::NONE)
            .style(Style::default().bg(Color::Reset)),
        area,
    );

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(6),
            Constraint::Length(1),
        ])
        .margin(1)
        .split(area);

    frame.render_widget(title_line(modal), chunks[0]);
    render_connections(frame, modal, chunks[1]);
    render_link_panel(frame, modal, chunks[2]);
    frame.render_widget(help_line(config).centered().blue(), chunks[3]);

    if let Some(WiredPrompt::ConfirmDelete { id, .. }) = &modal.prompt {
        render_confirm(frame, id);
    }
    if let Some(editor) = &mut modal.editor {
        render_editor(frame, editor);
    }
}

fn title_line(modal: &WiredModal) -> Line<'static> {
    let count = modal.entries.len();
    Line::from(vec![
        Span::styled(
            " Wired connections ",
            Style::default()
                .bold()
                .fg(Color::Green)
                .add_modifier(Modifier::UNDERLINED),
        ),
        Span::raw(format!(
            "— {count} profile{}",
            if count == 1 { "" } else { "s" }
        )),
    ])
}

fn render_connections(frame: &mut Frame, modal: &WiredModal, area: Rect) {
    let rows: Vec<Row> = modal
        .entries
        .iter()
        .map(|entry| {
            let marker = if entry.is_active() { "●" } else { "" };
            let auto = if entry.info.autoconnect { "●" } else { "" };
            let style = if entry.is_active() {
                Style::default().fg(Color::Green)
            } else {
                Style::default()
            };
            Row::new(vec![
                Cell::from(marker),
                Cell::from(entry.info.id.clone()),
                Cell::from(entry.info.settings.interface.clone()),
                Cell::from(entry.info.settings.ipv4.summary(false)),
                Cell::from(entry.state_label().to_string()),
                Cell::from(auto),
            ])
            .style(style)
        })
        .collect();

    let widths = [
        Constraint::Length(2),
        Constraint::Fill(2),
        Constraint::Length(14),
        Constraint::Fill(2),
        Constraint::Length(12),
        Constraint::Length(4),
    ];
    let table = Table::new(rows, widths)
        .header(
            Row::new(vec!["●", "Profile", "Interface", "IPv4", "State", "Auto"])
                .style(Style::default().bold().yellow())
                .bottom_margin(1),
        )
        .block(
            Block::default()
                .title(" Ethernet ")
                .title_style(Style::default().bold())
                .borders(Borders::ALL)
                .border_type(BorderType::Thick)
                .border_style(Style::default().fg(Color::Green))
                .padding(Padding::horizontal(1)),
        )
        .column_spacing(1)
        .row_highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White));

    let mut state = TableState::default().with_selected(Some(modal.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn render_link_panel(frame: &mut Frame, modal: &WiredModal, area: Rect) {
    let mut lines = Vec::new();
    if modal.devices.is_empty() {
        lines.push(Line::from("No Ethernet device detected").fg(Color::DarkGray));
    } else {
        for device in &modal.devices {
            let marker = if device.is_primary { "●" } else { "○" };
            let ip = device
                .ipv4
                .clone()
                .unwrap_or_else(|| "no address".to_string());
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {marker} {:<14} ", device.interface),
                    Style::default().bold(),
                ),
                Span::raw(ip),
            ]));
        }
    }

    if let Some(link) = &modal.link {
        let mut detail = Vec::new();
        if let Some(gateway) = &link.gateway {
            detail.push(format!("gateway {gateway}"));
        }
        if !link.dns.is_empty() {
            detail.push(format!("DNS {}", link.dns.join(", ")));
        }
        if !detail.is_empty() {
            lines.push(Line::from(detail.join(" · ")).fg(Color::DarkGray));
        }
    }

    let block = Block::default()
        .title(" Link ")
        .title_style(Style::default().bold())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .padding(Padding::horizontal(1));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn help_line(config: &Config) -> Line<'static> {
    Line::from(vec![
        key(config.ethernet.new),
        Span::raw(" New  "),
        key(config.ethernet.edit),
        Span::raw(" Edit  "),
        key(config.ethernet.delete),
        Span::raw(" Delete  "),
        key(config.ethernet.autoconnect),
        Span::raw(" Auto  "),
        Span::from("⏎").bold(),
        Span::raw(" Connect  "),
        key(config.vpn),
        Span::raw(" VPN  "),
        key(config.device.doctor),
        Span::raw(" Doctor  "),
        Span::from("q").bold(),
        Span::raw(" Quit"),
    ])
}

fn key(k: char) -> Span<'static> {
    Span::from(k.to_string()).bold()
}

/// Centered popup geometry, clamped so it never spills off a small terminal.
fn popup_area(frame: &Frame, width: u16, height: u16) -> Rect {
    let full = frame.area();
    let width = width.min(full.width.saturating_sub(2)).max(20);
    let height = height.min(full.height.saturating_sub(2)).max(6);
    Rect {
        x: full.x + (full.width.saturating_sub(width)) / 2,
        y: full.y + (full.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

/// y/n confirmation for a profile deletion.
fn render_confirm(frame: &mut Frame, id: &str) {
    let area = popup_area(frame, 54, 7);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default()
            .title(" Delete connection ")
            .title_style(Style::default().bold().fg(Color::Red))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Red))
            .padding(Padding::horizontal(1)),
        area,
    );
    let inner = Block::default().padding(Padding::horizontal(1)).inner(area);
    let text = Paragraph::new(vec![
        Line::from(format!("Delete \"{id}\"?")),
        Line::from(vec![
            Span::from("y").bold(),
            Span::raw(" Delete   "),
            Span::from("n/Esc").bold(),
            Span::raw(" Cancel"),
        ])
        .fg(Color::DarkGray),
    ]);
    frame.render_widget(text, inner);
}

/// The connection editor: three tabs, one row per field, with a focused-row
/// highlight, contextual hint and validation error.
fn render_editor(frame: &mut Frame, editor: &mut ConnectionEditor) {
    let area = popup_area(frame, 86, 24);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default()
            .title(editor.title())
            .title_style(Style::default().bold().fg(Color::White))
            .borders(Borders::ALL)
            .border_type(BorderType::Thick)
            .border_style(Style::default().fg(Color::Green))
            .padding(Padding::new(2, 2, 1, 0)),
        area,
    );

    let inner = Block::default()
        .padding(Padding::new(2, 2, 1, 0))
        .inner(area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let tabs = Line::from(
        super::EditorSection::ALL
            .iter()
            .map(|section| {
                let label = format!(" {} ", section.title());
                if *section == editor.section {
                    Span::styled(
                        label,
                        Style::default().fg(Color::Black).bg(Color::Green).bold(),
                    )
                } else {
                    Span::styled(label, Style::default().fg(Color::DarkGray))
                }
            })
            .collect::<Vec<_>>(),
    );
    let mut lines = vec![tabs, Line::from("")];

    let fields = editor.fields();
    for (index, field) in fields.iter().enumerate() {
        let focused = index == editor.field_index;
        let value = editor.display_value(*field);
        let max_value_width = (inner.width as usize).saturating_sub(18);
        let value = truncate(&value, max_value_width);
        let label_style = if focused {
            Style::default().fg(Color::Green).bold()
        } else {
            Style::default().fg(Color::Gray)
        };
        let value_style = if focused {
            Style::default().fg(Color::White).bg(Color::DarkGray)
        } else {
            Style::default().fg(Color::White)
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {:<16}", field.label()), label_style),
            Span::styled(
                format!(" {value:<width$} ", width = max_value_width),
                value_style,
            ),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(editor.focused_field().hint()).fg(Color::DarkGray));
    if let Some(error) = &editor.error {
        lines.push(Line::from(format!(" {error}")).fg(Color::Red).bold());
    } else {
        lines.push(Line::from(""));
    }
    lines.push(
        Line::from(" Tab field · PgUp/PgDn tab · ←/→ change · ⏎ save · Esc cancel").fg(Color::Blue),
    );

    let visible = lines.len().min(inner.height as usize);
    let paragraph = Paragraph::new(lines.into_iter().take(visible).collect::<Vec<_>>());
    frame.render_widget(paragraph, inner);

    // Keep the cursor on the active value so pasted/typed text lands visibly.
    if let Some(field) = fields.get(editor.field_index)
        && !field.is_choice()
    {
        let row = 2 + editor.field_index;
        if row < inner.height as usize {
            let input = editor.input_view(*field);
            let cursor_x = inner.x + 18 + input.cursor() as u16;
            frame.set_cursor_position((
                cursor_x.min(inner.x + inner.width - 1),
                inner.y + row as u16,
            ));
        }
    }
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    text.chars()
        .take(width.saturating_sub(1))
        .collect::<String>()
        + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_the_tail_marker() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("abcdefghij", 5), "abcd…");
    }
}
