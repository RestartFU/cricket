use super::*;

#[derive(Clone, Debug)]
pub struct Scoreboard {
    pub title: String,
    lines: Vec<String>,
    pub padding: bool,
    pub descending: bool,
}
impl Scoreboard {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            lines: vec![],
            padding: true,
            descending: false,
        }
    }
    pub fn set(&mut self, index: usize, text: &str) -> Result<()> {
        ensure!(index < 15, "line out of range");
        if index >= self.lines.len() {
            self.lines.resize(index + 1, String::new());
        }
        self.lines[index] = text.trim_end_matches('\n').into();
        Ok(())
    }
    pub fn remove(&mut self, index: usize) -> Option<String> {
        (index < self.lines.len()).then(|| self.lines.remove(index))
    }
    pub fn append(&mut self, text: &str) -> Result<()> {
        let lines = text.split('\n');
        ensure!(
            self.lines.len() + lines.clone().count() <= 15,
            "maximum 15 lines"
        );
        self.lines.extend(lines.map(str::to_owned));
        Ok(())
    }
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.lines.clone();
        if self.padding {
            for line in &mut lines {
                let width = self.title.len().saturating_sub(line.len() + 2).max(1);
                *line = format!(" {line}{}", " ".repeat(width));
            }
        }
        if self.descending {
            lines.reverse();
        }
        lines
    }
    pub fn packets(&self, previous: Option<&Self>) -> Result<Vec<RawPacket>> {
        let mut packets = vec![];
        let same = previous.filter(|b| b.title == self.title && b.descending == self.descending);
        if let Some(old) = same {
            if !old.lines.is_empty() {
                packets.push(old.scores(false).to_packet()?);
            }
        } else {
            if let Some(old) = previous {
                packets.push(
                    RemoveObjective {
                        objective_name: old.title.clone(),
                    }
                    .to_packet()?,
                );
            }
            packets.push(
                SetDisplayObjective {
                    display_slot: "sidebar".into(),
                    objective_name: self.title.clone(),
                    display_name: self.title.clone(),
                    criteria_name: "dummy".into(),
                    sort_order: self.descending.into(),
                }
                .to_packet()?,
            );
        }
        if !self.lines.is_empty() {
            packets.push(self.scores(true).to_packet()?);
        }
        Ok(packets)
    }
    fn scores(&self, add: bool) -> SetScore {
        SetScore {
            entries: self
                .lines()
                .into_iter()
                .enumerate()
                .map(|(i, text)| ScoreboardEntry {
                    entry_id: i as i64,
                    objective_name: self.title.clone(),
                    score: i as i32,
                    identity_type: if add { 3 } else { 0 },
                    display_name: if text.is_empty() {
                        format!("§{:x}", i + 1)
                    } else {
                        text
                    },
                    ..Default::default()
                })
                .collect(),
        }
    }
}
