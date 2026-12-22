//! Small, forgiving XML reader.
//!
//! Real project files are not always well-formed: some contain bare `&` in
//! names or declare the wrong encoding. A strict parser rejects them, the
//! original programs do not. This reader keeps going: unknown entities stay
//! as text and unmatched end tags are ignored.

#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// Text directly inside this element, entities resolved.
    pub text: String,
}

/// Deeper nesting than any real file; stops malicious input from exhausting the stack.
const MAX_DEPTH: usize = 200;

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Trimmed text of a child element, empty if missing.
    pub fn text_of(&self, name: &str) -> &str {
        self.child(name).map_or("", |c| c.text.trim())
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Option<T> {
        self.attr(name)?.trim().parse().ok()
    }

    /// Visit every descendant with the given name.
    pub fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.descendants(name, out);
        }
    }
}

pub fn parse(src: &str) -> Option<Node> {
    let mut stack = vec![Node::default()];
    let mut rest = src;
    while let Some(lt) = rest.find('<') {
        unescape_into(&rest[..lt], &mut stack.last_mut()?.text);
        rest = &rest[lt..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").unwrap_or(r.len());
            stack.last_mut()?.text.push_str(&r[..e]);
            rest = r.get(e + 3..).unwrap_or("");
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
        } else if let Some(r) = rest.strip_prefix("</") {
            let e = r.find('>').unwrap_or(r.len());
            let name = r[..e].trim();
            rest = r.get(e + 1..).unwrap_or("");
            // Close up to the matching element; ignore a stray end tag.
            if let Some(at) = stack.iter().skip(1).rposition(|n| n.name == name) {
                while stack.len() > at + 1 {
                    close(&mut stack);
                }
            }
        } else if rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
            let (node, open, r) = start_tag(&rest[1..]);
            rest = r;
            if open && stack.len() < MAX_DEPTH {
                stack.push(node);
            } else {
                stack.last_mut()?.children.push(node);
            }
        } else {
            // A bare '<' in text.
            stack.last_mut()?.text.push('<');
            rest = &rest[1..];
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop()?.children.into_iter().next()
}

fn close(stack: &mut Vec<Node>) {
    if let (Some(n), Some(parent)) = (stack.pop(), stack.last_mut()) {
        parent.children.push(n);
    }
}

/// `src` starts at the element name. Returns the node, whether it stays open, and the rest.
fn start_tag(src: &str) -> (Node, bool, &str) {
    let end = src
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(src.len());
    let mut node = Node {
        name: src[..end].to_string(),
        ..Node::default()
    };
    let mut rest = &src[end..];
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("/>") {
            return (node, false, r);
        }
        if let Some(r) = rest.strip_prefix('>') {
            return (node, true, r);
        }
        if rest.is_empty() {
            return (node, false, rest);
        }
        let key_end = rest
            .find(|c: char| c == '=' || c == '>' || c == '/' || c.is_whitespace())
            .unwrap_or(rest.len());
        let key = &rest[..key_end];
        let after = rest[key_end..].trim_start();
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            // Attribute without value, or a stray character: skip it.
            let step = key_end.max(rest.chars().next().map_or(1, char::len_utf8));
            rest = &rest[step..];
            continue;
        };
        let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'');
        let (raw, r) = match quote {
            Some(q) => {
                let e = value[1..].find(q).map_or(value.len(), |e| e + 1);
                (&value[1..e], value.get(e + 1..).unwrap_or(""))
            }
            None => {
                let e = value
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(value.len());
                (&value[..e], &value[e..])
            }
        };
        let mut v = String::new();
        unescape_into(raw, &mut v);
        node.attrs.push((key.to_string(), v));
        rest = r;
    }
}

fn unescape_into(mut s: &str, out: &mut String) {
    while let Some(amp) = s.find('&') {
        out.push_str(&s[..amp]);
        s = &s[amp..];
        // Entities are short; a ';' further away belongs to other text.
        let entity = s
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .and_then(|(e, _)| Some((entity(&s[1..e])?, e + 1)));
        let (c, len) = entity.unwrap_or(('&', 1));
        out.push(c);
        s = &s[len..];
    }
    out.push_str(s);
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_attributes_and_entities() {
        let n = parse("<?xml version=\"1.0\"?><a x='1' y=\"a&amp;b\"><!-- c --><b>5 &lt; 6 &#176;C</b><c/><b>2</b></a>").unwrap();
        assert_eq!(n.name, "a");
        assert_eq!(n.attr("y"), Some("a&b"));
        assert_eq!(n.number::<i32>("x"), Some(1));
        assert_eq!(n.text_of("b"), "5 < 6 °C");
        assert_eq!(n.all("b").count(), 2);
        assert!(n.child("c").is_some());
    }

    #[test]
    fn broken_input_is_read_as_far_as_possible() {
        let n = parse("<a><f>CO2 & O2.x</f><g>1 < 2</g></zz><h>ä &unknown; b</h>").unwrap();
        assert_eq!(n.text_of("f"), "CO2 & O2.x");
        assert_eq!(n.text_of("g"), "1 < 2");
        assert_eq!(n.text_of("h"), "ä &unknown; b");
        assert!(parse("").is_none() && parse("no xml").is_none());
        for cut in [
            "<a",
            "<a b",
            "<a b=",
            "<a b='",
            "<a b='x",
            "<a><b",
            "<a></",
            "<!--",
            "<![CDATA[",
        ] {
            let _ = parse(cut);
        }
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let _ = parse(&"<a>".repeat(200_000));
    }
}
