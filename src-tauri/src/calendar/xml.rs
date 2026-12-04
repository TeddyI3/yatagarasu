//! Minimal XML tree for WebDAV responses (`multistatus`).
//!
//! Only the local name of elements is considered (`d:href`, `D:href` and `href`
//! are the same thing): in CalDAV responses the names we need do not overlap
//! across namespaces.

use quick_xml::{events::Event, Reader};

#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// First descendant with that name (depth-first).
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.children.iter().find_map(|c| if c.name == name { Some(c) } else { c.find(name) })
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn trimmed(&self) -> &str {
        self.text.trim()
    }
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

const MAX_DEPTH: usize = 64;

pub fn parse(xml: &str) -> Result<Node, String> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Node> = vec![Node::default()];
    let bad = |e: quick_xml::Error| tr!("Invalid XML from the server: {0}", e);
    let start = |e: &quick_xml::events::BytesStart| Node {
        name: local(e.name().as_ref()),
        attrs: e
            .attributes()
            .flatten()
            .map(|a| (local(a.key.as_ref()), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default()))
            .collect(),
        ..Default::default()
    };
    loop {
        match reader.read_event().map_err(bad)? {
            Event::Start(e) => {
                // WebDAV responses have 6-8 levels; the limit keeps a hostile
                // document from exhausting the stack (recursive drop and search)
                if stack.len() > MAX_DEPTH {
                    return Err(tr!("Invalid XML from the server: too many nested levels"));
                }
                stack.push(start(&e))
            }
            Event::Empty(e) => {
                let n = start(&e);
                stack.last_mut().unwrap().children.push(n);
            }
            Event::End(_) => {
                if stack.len() < 2 {
                    return Err(tr!("Invalid XML from the server: unexpected closing tag"));
                }
                let n = stack.pop().unwrap();
                stack.last_mut().unwrap().children.push(n);
            }
            Event::Text(t) => stack.last_mut().unwrap().text.push_str(&t.into_inner()),
            Event::CData(t) => stack.last_mut().unwrap().text.push_str(&t.into_inner()),
            Event::GeneralRef(r) => {
                let c = match r.resolve_char_ref() {
                    Ok(Some(c)) => Some(c),
                    _ => match r.into_inner().as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        _ => None,
                    },
                };
                if let Some(c) = c {
                    stack.last_mut().unwrap().text.push(c);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut root = stack.into_iter().next().unwrap();
    root.children.pop().ok_or_else(|| tr!("Empty XML response"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names_and_entities() {
        let x = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/a%20b/</d:href>
            <d:propstat><d:prop><C:calendar-data xmlns:C="urn:ietf:params:xml:ns:caldav">A &amp; B&#13;
X</C:calendar-data><x:comp name='VEVENT'/></d:prop></d:propstat></d:response></d:multistatus>"#;
        let n = parse(x).unwrap();
        assert_eq!(n.name, "multistatus");
        let r = n.child("response").unwrap();
        assert_eq!(r.child("href").unwrap().trimmed(), "/a%20b/");
        assert_eq!(r.find("calendar-data").unwrap().text, "A & B\r\nX");
        assert_eq!(r.find("comp").unwrap().attr("name"), Some("VEVENT"));
    }

    #[test]
    fn deep_nesting_is_rejected() {
        let x = "<a>".repeat(100_000) + &"</a>".repeat(100_000);
        assert!(parse(&x).is_err());
    }
}
