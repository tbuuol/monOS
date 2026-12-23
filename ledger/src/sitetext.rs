//! MeshText als HTML, und Namen, die einem vertippten aehnlich sind (arcade-v1 namesites.rs draw, close_matches)

use arcade_ledger::sites;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;")
}

/// Ein Teil eines Pfads, kodiert; "/" bleibt
pub fn quote(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// MeshText Zeile fuer Zeile. Verweise fuehren unter `base`, `here` ist der Name der Seite selbst.
pub fn draw(text: &str, here: &str, base: &str) -> String {
    let (mut out, mut pre) = (Vec::new(), false);
    for line in sites::py_lines(text) {
        if line.starts_with("```") {
            out.push(if pre { "</pre>" } else { "<pre>" }.to_string());
            pre = !pre;
            continue;
        }
        if pre {
            out.push(esc(line));
            continue;
        }
        let s = line.trim_end();
        if let Some(rest) = s.strip_prefix("=>") {
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            if let Some(target) = parts.next().filter(|t| !t.is_empty()) {
                let to = if target.starts_with('/') { format!("{here}{target}") } else { target.strip_prefix("mesh://").unwrap_or(target).to_string() };
                let label = parts.next().map(str::trim_start).filter(|l| !l.is_empty()).unwrap_or(target);
                out.push(format!("<p class=\"l\"><a href=\"{}\">{}</a></p>", esc(&format!("{base}{to}")), esc(label)));
            }
        } else if let Some((alt, id)) = picture(s.trim()) {
            out.push(format!("<p class=\"pic\"><img src=\"/content/{}\" alt=\"{}\" style=\"max-width:100%;image-rendering:pixelated\"></p>", esc(&id), esc(alt)));
        } else if let Some(h) = s.strip_prefix("### ") {
            out.push(format!("<h3>{}</h3>", esc(h)));
        } else if let Some(h) = s.strip_prefix("## ") {
            out.push(format!("<h2>{}</h2>", esc(h)));
        } else if let Some(h) = s.strip_prefix("# ") {
            out.push(format!("<h1>{}</h1>", esc(h)));
        } else if let Some(li) = s.strip_prefix("* ") {
            out.push(format!("<p class=\"li\">&bull; {}</p>", esc(li)));
        } else if let Some(q) = s.strip_prefix('>') {
            out.push(format!("<blockquote>{}</blockquote>", esc(q.trim())));
        } else if !s.is_empty() {
            out.push(format!("<p>{}</p>", esc(s)));
        }
    }
    if pre {
        out.push("</pre>".to_string());
    }
    out.join("\n")
}

/// "![Text](Kennung einer Inschrift)"
fn picture(s: &str) -> Option<(&str, String)> {
    let (alt, rest) = s.strip_prefix("![")?.split_once("](")?;
    let id = rest.strip_suffix(')')?.trim().to_lowercase();
    (!alt.contains(']') && sites::is_inscription_id(&id)).then_some((alt, id))
}

/// Zeichen in gleichen Stuecken: das laengste zuerst, dann links und rechts davon (Pythons difflib)
fn matching(a: &[char], b: &[char]) -> usize {
    let (mut at, mut best) = ((0, 0), 0);
    let mut prev = vec![0usize; b.len() + 1];
    for i in 0..a.len() {
        let mut row = vec![0usize; b.len() + 1];
        for j in 0..b.len() {
            if a[i] == b[j] {
                row[j + 1] = prev[j] + 1;
                if row[j + 1] > best {
                    best = row[j + 1];
                    at = (i + 1 - best, j + 1 - best);
                }
            }
        }
        prev = row;
    }
    if best == 0 {
        return 0;
    }
    best + matching(&a[..at.0], &b[..at.1]) + matching(&a[at.0 + best..], &b[at.1 + best..])
}

/// Bis zu drei von `known`, die `word` am aehnlichsten sind
pub fn close(word: &str, known: &[String]) -> Vec<String> {
    let w: Vec<char> = word.chars().take(200).collect();
    let mut found: Vec<(f64, &String)> = known.iter().map(|k| {
        let c: Vec<char> = k.chars().take(200).collect();
        (2.0 * matching(&c, &w) as f64 / (c.len() + w.len()).max(1) as f64, k)
    }).filter(|(r, _)| *r >= 0.75).collect();
    found.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| y.1.cmp(x.1)));
    found.into_iter().take(3).map(|(_, k)| k.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die Erwartungen aus arcade-v1 namesites.rs
    #[test]
    fn meshtext_is_drawn_and_close_names_are_found() {
        let id = format!("{}i0", "ab".repeat(32));
        let text = format!("# Hi <you>\n=> /about About us\n=> mesh://other.mesh\n![a cat]({id})\n```\n<raw>\n```\n* one\n> said\nplain");
        let html = draw(&text, "yours.mesh", "/site/main/");
        assert_eq!(html, format!("<h1>Hi &lt;you&gt;</h1>\n<p class=\"l\"><a href=\"/site/main/yours.mesh/about\">About us</a></p>\n<p class=\"l\"><a href=\"/site/main/other.mesh\">mesh://other.mesh</a></p>\n<p class=\"pic\"><img src=\"/content/{id}\" alt=\"a cat\" style=\"max-width:100%;image-rendering:pixelated\"></p>\n<pre>\n&lt;raw&gt;\n</pre>\n<p class=\"li\">&bull; one</p>\n<blockquote>said</blockquote>\n<p>plain</p>"));
        assert!(!draw("=> javascript:alert(1) x", "a.b", "/site/x/").contains("\"javascript:"));
        let known = ["arcade.arcade", "home.arcade", "frog.pepe"].map(String::from);
        assert_eq!(close("arcad.arcade", &known), ["arcade.arcade"]);
        assert!(close("zzz.doge", &known).is_empty());
        assert_eq!(quote("a b/ü"), "a%20b/%C3%BC");
    }
}
