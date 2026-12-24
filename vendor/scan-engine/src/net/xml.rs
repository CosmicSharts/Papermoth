//! A forgiving reader for the small XML files that scanners send. It ignores name spaces, unknown
//! entities and wrong nesting, because some scanners get those wrong.

#[derive(Default, Debug)]
pub(crate) struct Node {
    /// Without its name space.
    pub name: String,
    pub text: String,
    pub kids: Vec<Node>,
}

const DEEPEST: usize = 40;

impl Node {
    /// Read a file. `None` when there is no element in it at all.
    pub fn read(bytes: &[u8]) -> Option<Node> {
        let s = String::from_utf8_lossy(bytes);
        let mut stack: Vec<Node> = vec![Node::default()];
        let mut rest = s.as_ref();
        while let Some(at) = rest.find('<') {
            let text = &rest[..at];
            if !text.trim().is_empty()
                && let Some(n) = stack.last_mut()
            {
                n.text.push_str(&plain(text.trim()));
            }
            rest = &rest[at..];
            let skip = |end: &str| rest.find(end).map_or("", |e| &rest[e + end.len()..]);
            if rest.starts_with("<!--") {
                rest = skip("-->");
            } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
                let end = r.find("]]>").unwrap_or(r.len());
                if let Some(n) = stack.last_mut() {
                    n.text.push_str(&r[..end]);
                }
                rest = r.get(end + 3..).unwrap_or("");
            } else if rest.starts_with("<?") || rest.starts_with("<!") {
                rest = skip(">");
            } else {
                let end = rest.find('>').unwrap_or(rest.len());
                let tag = &rest[1..end];
                rest = rest.get(end + 1..).unwrap_or("");
                let name = |t: &str| {
                    let t = t.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
                    t.rsplit(':').next().unwrap_or("").to_string()
                };
                if let Some(t) = tag.strip_prefix('/') {
                    // Close up to the element of this name; ignore an end that has no start.
                    let n = name(t.trim());
                    if let Some(i) = stack.iter().rposition(|x| x.name == n).filter(|i| *i > 0) {
                        while stack.len() > i {
                            fold(&mut stack);
                        }
                    }
                } else {
                    let n = Node { name: name(tag), ..Default::default() };
                    if n.name.is_empty() {
                        continue;
                    }
                    stack.push(n);
                    if tag.ends_with('/') || stack.len() > DEEPEST {
                        fold(&mut stack);
                    }
                }
            }
        }
        while stack.len() > 1 {
            fold(&mut stack);
        }
        stack.pop().filter(|r| !r.kids.is_empty())
    }

    /// The first element of this name, at any depth.
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find_map(|k| if k.name == name { Some(k) } else { k.find(name) })
    }
    /// All elements of this name, at any depth.
    pub fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for k in &self.kids {
            if k.name == name {
                out.push(k);
            }
            k.all(name, out);
        }
    }
    pub fn every(&self, name: &str) -> Vec<&Node> {
        let mut v = vec![];
        self.all(name, &mut v);
        v
    }
    /// The text of the first element of this name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.find(name).map(|n| n.text.as_str())
    }
    pub fn number(&self, name: &str) -> Option<u32> {
        self.get(name)?.trim().parse::<f64>().ok().filter(|v| *v >= 0.).map(|v| v as u32)
    }
}

fn fold(stack: &mut Vec<Node>) {
    if let Some(k) = stack.pop()
        && let Some(p) = stack.last_mut()
    {
        p.kids.push(k);
    }
}

fn plain(s: &str) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|e| *e < 10);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => {
                let v = if let Some(h) = n.strip_prefix("#x") { u32::from_str_radix(h, 16).ok() } else { n.strip_prefix('#')?.parse().ok() };
                v.and_then(char::from_u32)
            }
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Make text safe inside XML.
pub(crate) fn safe(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_odd_files() {
        let x = Node::read(b"\xEF\xBB\xBF<?xml version='1.0'?><!-- a --><s:A xmlns:s='x'><b:C a=\"1\">1 &amp; 2</b:C><D/><E><![CDATA[<x>]]></E><F>5</F></s:A>").unwrap();
        assert_eq!(x.get("C"), Some("1 & 2"));
        assert_eq!(x.get("E"), Some("<x>"));
        assert_eq!(x.number("F"), Some(5));
        assert!(x.find("D").is_some());
        // Wrong nesting, a missing end and an unknown entity.
        let y = Node::read(b"<A><B><C>x &nbsp; y</B><D>7</D>").unwrap();
        assert_eq!(y.get("C"), Some("x &nbsp; y"));
        assert_eq!(y.number("D"), Some(7));
        assert!(y.find("A").unwrap().kids.iter().any(|k| k.name == "D"));
        assert!(Node::read(b"not xml").is_none());
        assert!(Node::read(&b"<a>".repeat(100_000)).is_some());
    }
}
