//! Server-sent events: lines of text, of which only the data counts.

/// The lines as they come.
#[derive(Debug, Default)]
pub struct Lines {
    /// The line that has not ended yet.
    rest: Vec<u8>,
    /// The data of the event that has not ended yet.
    data: Option<String>,
}

impl Lines {
    /// The data of the events that end within `bytes`.
    pub fn read(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut events = Vec::new();
        for byte in bytes {
            if *byte != b'\n' {
                self.rest.push(*byte);
                continue;
            }
            let line = std::mem::take(&mut self.rest);
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                events.extend(self.data.take());
            } else if let Some(data) = line.strip_prefix("data:") {
                let data = data.strip_prefix(' ').unwrap_or(data);
                match &mut self.data {
                    Some(known) => {
                        known.push('\n');
                        known.push_str(data);
                    }
                    None => self.data = Some(data.to_owned()),
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests;
