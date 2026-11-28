//! A progress bar on stderr: one line, redrawn in place. It draws only when
//! stderr is a terminal, so a redirected run prints nothing extra.

use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

pub struct Bar {
    on: bool,
    last: Option<Instant>,
    /// The fraction last drawn (0 to 1), so a clear knows the line is in use.
    drawn: bool,
}

impl Bar {
    pub fn new() -> Bar {
        Bar {
            on: std::io::stderr().is_terminal(),
            last: None,
            drawn: false,
        }
    }

    /// Shows `frac` (0 to 1) with a label. Redraws at most about every 40 ms,
    /// and always at the end.
    pub fn set(&mut self, frac: f64, label: &str) {
        if !self.on {
            return;
        }
        let frac = frac.clamp(0.0, 1.0);
        let due = self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(40));
        if !due && frac < 1.0 {
            return;
        }
        self.last = Some(Instant::now());
        let cols = std::env::var("COLUMNS")
            .ok()
            .and_then(|c| c.parse::<usize>().ok())
            .unwrap_or(80);
        // The bar fills what the label leaves of the line.
        let width = cols
            .saturating_sub(label.chars().count() + 12)
            .clamp(10, 40);
        let filled = (frac * width as f64).round() as usize;
        let mut line = String::from("\r\x1b[2K[");
        line.push_str(&"#".repeat(filled));
        line.push_str(&"-".repeat(width - filled));
        line.push_str(&format!("] {:>3.0}% ", frac * 100.0));
        let label: String = label
            .chars()
            .take(cols.saturating_sub(width + 12))
            .collect();
        line.push_str(&label);
        let mut err = std::io::stderr();
        let _ = err.write_all(line.as_bytes());
        let _ = err.flush();
        self.drawn = true;
    }

    /// Clears the bar's line, so a message can be printed above where it was.
    pub fn clear(&mut self) {
        if self.on && self.drawn {
            let mut err = std::io::stderr();
            let _ = err.write_all(b"\r\x1b[2K");
            let _ = err.flush();
            self.drawn = false;
        }
    }

    /// Leaves the bar on screen as it is (its last fraction), and ends its
    /// line, so the next message starts below it.
    pub fn finish(&mut self) {
        if self.on && self.drawn {
            let mut err = std::io::stderr();
            let _ = err.write_all(b"\n");
            let _ = err.flush();
            self.drawn = false;
        }
    }
}
