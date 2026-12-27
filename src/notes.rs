//! Zeigt Release-Notizen (einfaches Markdown) formatiert an: Überschriften,
//! Listen, Fettdruck, Code und Links. Unbekanntes bleibt als Text stehen.

use eframe::egui::{self, FontId, TextFormat, TextStyle, text::LayoutJob};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Normal,
    Strong,
    Code,
}

#[derive(Debug, PartialEq)]
enum Line<'a> {
    Blank,
    Rule,
    Heading(&'a str),
    /// Einrückungstiefe, Zeichen davor („•“ oder „1.“), Text
    Item(usize, String, &'a str),
    Text(&'a str),
    Code(&'a str),
}

fn parse_lines(src: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut fenced = false;
    for raw in src.lines() {
        let t = raw.trim();
        if t.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            out.push(Line::Code(raw));
            continue;
        }
        if t.starts_with("<!--") && t.ends_with("-->") {
            continue;
        }
        if t.is_empty() {
            out.push(Line::Blank);
            continue;
        }
        if t.len() >= 3 && ['-', '*', '_'].iter().any(|c| t.chars().all(|x| x == *c)) {
            out.push(Line::Rule);
            continue;
        }
        let hashes = t.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            out.push(Line::Heading(t[hashes..].trim().trim_end_matches('#').trim_end()));
            continue;
        }
        let depth = (raw.len() - raw.trim_start().len()) / 2;
        if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
            out.push(Line::Item(depth, "•".into(), rest.trim_start()));
            continue;
        }
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=3).contains(&digits) {
            if let Some(rest) = t[digits..].strip_prefix(". ") {
                out.push(Line::Item(depth, format!("{}.", &t[..digits]), rest.trim_start()));
                continue;
            }
        }
        out.push(Line::Text(t));
    }
    out
}

/// Zerlegt eine Zeile in formatierte Abschnitte. Zeichen ohne Gegenstück
/// (z. B. ein einzelnes `**`) bleiben sichtbar.
fn parse_inline(src: &str) -> Vec<(String, Style)> {
    fn push(out: &mut Vec<(String, Style)>, text: &str, style: Style) {
        match out.last_mut() {
            Some((t, s)) if *s == style => t.push_str(text),
            _ => out.push((text.to_string(), style)),
        }
    }
    fn walk(mut s: &str, style: Style, out: &mut Vec<(String, Style)>) {
        while let Some(c) = s.chars().next() {
            if let Some(rest) = s.strip_prefix('`') {
                if let Some(end) = rest.find('`').filter(|e| *e > 0) {
                    push(out, &rest[..end], Style::Code);
                    s = &rest[end + 1..];
                    continue;
                }
            }
            if let Some(rest) = s.strip_prefix("**") {
                if let Some(end) = rest.find("**").filter(|e| *e > 0) {
                    walk(&rest[..end], Style::Strong, out);
                    s = &rest[end + 2..];
                    continue;
                }
            }
            // [Text](Adresse): nur der Text; die Seite selbst ist im Dialog verlinkt.
            if let Some(rest) = s.strip_prefix('[') {
                if let Some(mid) = rest.find("](").filter(|m| *m > 0) {
                    if let Some(end) = rest[mid + 2..].find(')') {
                        walk(&rest[..mid], style, out);
                        s = &rest[mid + 2 + end + 1..];
                        continue;
                    }
                }
            }
            // Maskierte Formatierungszeichen; Backslashes in Pfaden bleiben.
            if let Some(rest) = s.strip_prefix('\\') {
                if let Some(e) = rest.chars().next().filter(|e| "*_`[]#".contains(*e)) {
                    push(out, &rest[..e.len_utf8()], style);
                    s = &rest[e.len_utf8()..];
                    continue;
                }
            }
            push(out, &s[..c.len_utf8()], style);
            s = &s[c.len_utf8()..];
        }
    }
    let mut out = Vec::new();
    walk(src, Style::Normal, &mut out);
    out
}

/// Notizen in beiden Sprachen trennt eine Zeile `<!-- deutsch -->`:
/// oben steht Englisch, darunter Deutsch. Ohne sie gelten alle für beide.
pub fn for_language(src: &str, english: bool) -> &str {
    match src.split_once("<!-- deutsch -->") {
        Some((en, de)) => if english { en } else { de }.trim().trim_end_matches("---").trim_end(),
        None => src,
    }
}

fn job(ui: &egui::Ui, text: &str, heading: bool) -> LayoutJob {
    let v = ui.visuals();
    let mut body = TextStyle::Body.resolve(ui.style());
    if heading {
        body.size *= 1.15;
    }
    let mono = FontId::monospace(body.size * 0.95);
    let mut job = LayoutJob::default();
    for (t, style) in parse_inline(text) {
        let format = match style {
            Style::Code => TextFormat { font_id: mono.clone(), color: v.strong_text_color(), background: v.widgets.inactive.weak_bg_fill, ..Default::default() },
            Style::Strong => TextFormat::simple(body.clone(), v.strong_text_color()),
            Style::Normal if heading => TextFormat::simple(body.clone(), v.strong_text_color()),
            Style::Normal => TextFormat::simple(body.clone(), v.text_color()),
        };
        job.append(&t, 0.0, format);
    }
    job
}

pub fn show(ui: &mut egui::Ui, src: &str) {
    let mut first = true;
    for line in parse_lines(src) {
        match line {
            Line::Blank => {
                ui.add_space(4.0);
            }
            Line::Rule => {
                ui.separator();
            }
            Line::Heading(t) => {
                if !first {
                    ui.add_space(4.0);
                }
                let j = job(ui, t, true);
                ui.label(j);
            }
            Line::Item(depth, mark, t) => {
                let j = job(ui, t, false);
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0 + 14.0 * depth.min(4) as f32);
                    ui.label(mark);
                    // Eigene Spalte, damit Folgezeilen bündig unter dem Text stehen.
                    ui.vertical(|ui| ui.label(j));
                });
            }
            Line::Text(t) => {
                let j = job(ui, t, false);
                ui.label(j);
            }
            Line::Code(t) => {
                ui.label(egui::RichText::new(t).monospace());
            }
        }
        first = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        parse_inline(s).into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn inline_formatting() {
        assert_eq!(
            parse_inline("**Neu** – `data` mit"),
            vec![
                ("Neu".into(), Style::Strong),
                (" – ".into(), Style::Normal),
                ("data".into(), Style::Code),
                (" mit".into(), Style::Normal),
            ]
        );
        assert_eq!(plain("siehe [Seite](https://e/x) hier"), "siehe Seite hier");
        assert_eq!(plain(r"%APPDATA%\FerroTasks und \*"), r"%APPDATA%\FerroTasks und *");
        // Ohne Gegenstück bleibt alles stehen
        for s in ["2 ** 3", "ein ` allein", "[offen", "****", "``", "größe_ä 💡"] {
            assert_eq!(plain(s), s);
        }
    }

    #[test]
    fn two_languages() {
        let n = "- New\r\n\r\n---\r\n<!-- deutsch -->\r\n- Neu\r\n";
        assert_eq!((for_language(n, true), for_language(n, false)), ("- New", "- Neu"));
        assert_eq!(for_language("- Neu", true), "- Neu");
    }

    #[test]
    fn line_kinds() {
        assert_eq!(
            parse_lines("## Neu\r\n\r\n- A\r\n  - B\r\n2. C\r\n---\r\n**Fett**\r\n#1 kein Titel\r\n```\r\n# x\r\n```\r\n<!-- weg -->"),
            vec![
                Line::Heading("Neu"),
                Line::Blank,
                Line::Item(0, "•".into(), "A"),
                Line::Item(1, "•".into(), "B"),
                Line::Item(0, "2.".into(), "C"),
                Line::Rule,
                Line::Text("**Fett**"),
                Line::Text("#1 kein Titel"),
                Line::Code("# x"),
            ]
        );
    }
}
