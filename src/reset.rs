use crate::nm::Mode;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Text},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph},
};

/// Mode-switch popup. Ethernet is always available; WiFi modes are shown with
/// a note when the machine has no wireless adapter.
#[derive(Debug)]
pub struct Reset {
    pub enable: bool,
    pub selected_mode: Mode,
    pub current_mode: Mode,
    pub has_wifi: bool,
}

impl Reset {
    pub fn new(current_mode: Mode, has_wifi: bool) -> Self {
        Self {
            enable: false,
            selected_mode: current_mode,
            current_mode,
            has_wifi,
        }
    }

    /// Wraps through the three modes, j/k style.
    pub fn cycle(&mut self, delta: isize) {
        const MODES: [Mode; 3] = [Mode::Ethernet, Mode::Station, Mode::Ap];
        let index = MODES
            .iter()
            .position(|m| *m == self.selected_mode)
            .unwrap_or(0);
        self.selected_mode =
            MODES[(index as isize + delta).rem_euclid(MODES.len() as isize) as usize];
    }

    pub fn render(&self, frame: &mut Frame) {
        let popup_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Fill(1),
                Constraint::Length(12),
                Constraint::Fill(1),
            ])
            .flex(ratatui::layout::Flex::SpaceBetween)
            .split(frame.area());

        let area = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Fill(1),
                Constraint::Length(52),
                Constraint::Fill(1),
            ])
            .flex(ratatui::layout::Flex::SpaceBetween)
            .split(popup_layout[1])[1];

        let inner = Block::default().padding(Padding::uniform(1)).inner(area);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Fill(1),
                Constraint::Length(1),
            ])
            .split(inner);

        frame.render_widget(Clear, area);
        frame.render_widget(
            Block::new()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .style(Style::default().fg(Color::Green))
                .border_style(Style::default().fg(Color::Green)),
            area,
        );

        frame.render_widget(
            Paragraph::new("Select the desired mode:").alignment(Alignment::Center),
            rows[0],
        );
        for (mode, row) in [
            (Mode::Ethernet, rows[1]),
            (Mode::Station, rows[2]),
            (Mode::Ap, rows[3]),
        ] {
            let selected = self.selected_mode == mode;
            let current = self.current_mode == mode;
            let marker = if selected { "󰡔" } else { " " };
            let mut label = format!("{marker} {}", title(mode));
            if current {
                label.push_str(" (current)");
            }
            if mode.requires_wifi() && !self.has_wifi {
                label.push_str(" — no WiFi device");
            }
            let style = if selected {
                Style::default().fg(Color::Green).bold()
            } else {
                Style::default().fg(Color::White)
            };
            frame.render_widget(Paragraph::new(Text::from(label)).style(style), row);
        }

        frame.render_widget(
            Paragraph::new(Line::from(" j/k: Move · Enter: Confirm · Esc: Cancel ").blue())
                .alignment(Alignment::Center),
            rows[5],
        );
    }
}

fn title(mode: Mode) -> &'static str {
    match mode {
        Mode::Ethernet => "Ethernet",
        Mode::Station => "Station (WiFi)",
        Mode::Ap => "Access Point",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_switcher_starts_on_current_mode_and_wraps() {
        let mut reset = Reset::new(Mode::Ethernet, true);
        assert_eq!(reset.selected_mode, Mode::Ethernet);
        reset.cycle(-1);
        assert_eq!(reset.selected_mode, Mode::Ap);
        reset.cycle(1);
        assert_eq!(reset.selected_mode, Mode::Ethernet);
        reset.cycle(1);
        assert_eq!(reset.selected_mode, Mode::Station);
    }
}
