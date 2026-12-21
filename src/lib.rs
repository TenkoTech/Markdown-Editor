//! Section navigation and source search belong to the reader. Tenko's inert
//! Markdown control still enforces the HTML, link and embedded-media policy.
use tenko_data_viewer::{clipped, event_key, json, option, Source, Ui, Value, Viewer};

tenko_data_viewer::export_viewer!(Markdown);

const OUTLINE_PAGE: usize = 60;
const OUTLINE_LIMIT: usize = 2048;

struct Heading {
    title: String,
    level: usize,
    offset: usize,
    line: usize,
}

#[derive(Default)]
struct Markdown {
    source: Source,
    headings: Vec<Heading>,
    selected: Option<usize>,
    show_source: bool,
    words: usize,
}

// Keep fenced examples and indented code out of the outline. The Markdown
// renderer is authoritative for the document itself.
fn outline(text: &str) -> Vec<Heading> {
    let mut headings = Vec::new();
    let mut fence: Option<(u8,usize)> = None;
    let mut previous = None;
    let mut offset = 0;
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_start_matches('\u{feff}').trim_end();
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let before = previous.take();
        if indent >= 4 || trimmed.starts_with('\t') || trimmed.is_empty() { continue; }
        let first = trimmed.as_bytes()[0];
        let run = trimmed.bytes().take_while(|&b| b == first).count();
        if let Some((marker, width)) = fence {
            if first == marker && run >= width && run == trimmed.len() { fence = None; }
            continue;
        }
        if matches!(first,b'~' | 0x60) && run >= 3 {
            fence = Some((first, run));
            continue;
        }
        if first == b'#' && run <= 6 && trimmed[run..].starts_with([' ', '\t']) {
            let raw_title = trimmed[run..].trim();
            let without_closing = raw_title.trim_end_matches('#');
            let title = if without_closing.ends_with([' ', '\t']) { without_closing.trim_end() } else { raw_title };
            headings.push(Heading { title:clipped(title,220).to_owned(), level:run, offset:start, line:i+1 });
        } else if matches!(first,b'=' | b'-') && run == trimmed.len() {
            if let Some((title, offset)) = before {
                headings.push(Heading { title, level:if first == b'=' { 1 } else { 2 }, offset, line:i });
            }
        } else {
            previous = Some((clipped(trimmed,220).to_owned(), start));
        }
        if headings.len() == OUTLINE_LIMIT { break; }
    }
    headings
}

impl Viewer for Markdown {
    const MAX_TEXT_BYTES: usize = 256 * 1024;

    fn defaults(&mut self, settings: &Value) {
        self.show_source = settings["start-view"] == "source";
    }

    fn load(&mut self, _: &str, text: String) -> Result<(), String> {
        if !text.is_empty() && self.source.text() == text { return Ok(()); }
        let headings = outline(&text);
        if let Some(old) = self.selected.and_then(|i| self.headings.get(i)) {
            self.selected = headings.iter().enumerate().filter(|(_, h)| h.title == old.title && h.level == old.level)
                .min_by_key(|(_,h)| h.line.abs_diff(old.line)).map(|(i, _)| i);
        }
        self.selected = self.selected.filter(|&i| i < headings.len());
        self.headings = headings;
        self.words = text.split_whitespace().count();
        self.source.load(text);
        Ok(())
    }

    fn draw(&mut self, ui: &mut Ui) {
        ui.button("toolbar","toggle",if self.show_source { "Read" } else { "Source" },false);
        if !self.headings.is_empty() {
            let base = self.selected.unwrap_or(0) / OUTLINE_PAGE * OUTLINE_PAGE;
            let mut options = vec![option("all", "Whole document")];
            for (i, h) in self.headings.iter().enumerate().skip(base).take(OUTLINE_PAGE) {
                options.push(option(&i.to_string(), &format!("{} · {} {}",h.line,"#".repeat(h.level),h.title)));
            }
            let selected = self.selected.map_or_else(|| "all".to_owned(), |i| i.to_string());
            ui.choices("toolbar","section","Section",&selected,options);
            ui.button("toolbar","before","Previous section",self.selected.is_none());
            ui.button("toolbar","after","Next section",self.selected == Some(self.headings.len()-1));
            if self.headings.len() > OUTLINE_PAGE {
                ui.button("toolbar","earlier","Earlier headings",base == 0);
                ui.button("toolbar","later","Later headings",base + OUTLINE_PAGE >= self.headings.len());
            }
        }
        let plus = if self.headings.len() == OUTLINE_LIMIT { "+" } else { "" };
        ui.caption("summary",format!("{} words · {} lines · {}{plus} headings",self.words,self.source.lines,self.headings.len()));
        if self.show_source { return self.source.draw(ui); }
        let body = self.source.text();
        let text = if let Some(index) = self.selected {
            let heading = &self.headings[index];
            let end = self.headings[index+1..].iter().find(|h| h.level <= heading.level).map_or(body.len(),|h|h.offset);
            &body[heading.offset..end]
        } else { body };
        if json!(text).to_string().len() > 900 * 1024 {
            // Unusual control-heavy text can expand sixfold in the JSON reply.
            self.show_source = true;
            ui.caption("expanded","This section contains too many control characters. Showing the paged source.");
            self.source.draw(ui);
        } else if text.is_empty() {
            ui.caption("empty","This file is empty.");
        } else {
            ui.push("markdown", "root", "markdown", json!({"text":text}));
        }
    }

    fn event(&mut self, event: &Value) -> bool {
        let total = self.headings.len();
        match event_key(event) {
            ("activate","toggle") => self.show_source = !self.show_source,
            ("change","section") => {
                self.selected = match event["value"].as_str() {
                    Some("all") => None,
                    Some(value) => value.parse::<usize>().ok().filter(|&i| i < total),
                    None => return false,
                };
            }
            ("activate","before") => self.selected = self.selected.and_then(|i| i.checked_sub(1)),
            ("activate","after") => self.selected = Some(self.selected.map_or(0, |i| i+1)).filter(|&i| i < total),
            ("activate","earlier") => self.selected = self.selected.map(|i| i.saturating_sub(OUTLINE_PAGE)),
            ("activate","later") if total > 0 => self.selected = Some((self.selected.unwrap_or(0)+OUTLINE_PAGE).min(total-1)),
            _ => return self.source.event(event),
        }
        if self.show_source {
            self.source.show_line(self.selected.map_or(1,|i| self.headings[i].line));
        }
        true
    }

    fn save(&self) -> Value {
        json!({"source":self.source.save(),"showSource":self.show_source,"section":self.selected})
    }
    fn restore(&mut self, state: &Value) {
        self.source.restore(&state["source"]);
        self.show_source = state["showSource"] == true;
        self.selected = state["section"].as_u64().filter(|&i| i < OUTLINE_LIMIT as u64).map(|i| i as usize);
    }
}
