//! Bounded RSS/Atom parsing. Fetching is deliberately delegated to the configured
//! application network policy; this parser never performs an external request.
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeedError {
    Limit,
    InvalidXml(&'static str),
    UnsupportedDocument,
}
#[derive(Clone, Copy, Debug)]
pub struct FeedLimits {
    pub bytes: usize,
    pub nodes: usize,
    pub depth: usize,
    pub items: usize,
    pub field_bytes: usize,
}
impl Default for FeedLimits {
    fn default() -> Self {
        Self {
            bytes: 2 * 1024 * 1024,
            nodes: 50_000,
            depth: 32,
            items: 1000,
            field_bytes: 8192,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeedItem {
    pub id: String,
    pub title: String,
    pub download_url: String,
    pub published_text: Option<String>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeedDocument {
    pub items: Vec<FeedItem>,
    pub unsupported_items: usize,
}

enum Token {
    Start(String, BTreeMap<String, String>, bool),
    End(String),
    Text(String),
}
struct Item {
    id: String,
    title: String,
    link: String,
    enclosure: String,
    published: String,
}
impl Item {
    fn new() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            link: String::new(),
            enclosure: String::new(),
            published: String::new(),
        }
    }
}
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

pub fn parse(input: &str, limits: FeedLimits) -> Result<FeedDocument, FeedError> {
    if input.len() > limits.bytes || limits.depth == 0 || limits.field_bytes == 0 {
        return Err(FeedError::Limit);
    }
    if input
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
    {
        return Err(FeedError::InvalidXml("control character"));
    }
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let tokens = tokenize(input, limits.nodes)?;
    let mut stack: Vec<String> = Vec::new();
    let mut item: Option<Item> = None;
    let mut root = None;
    let mut closed_root = false;
    let mut result = FeedDocument {
        items: Vec::new(),
        unsupported_items: 0,
    };
    for token in tokens {
        match token {
            Token::Start(name, attributes, empty) => {
                if closed_root {
                    return Err(FeedError::InvalidXml("multiple roots"));
                }
                if root.is_none() {
                    if !matches!(
                        local(&name).to_ascii_lowercase().as_str(),
                        "rss" | "feed" | "rdf"
                    ) {
                        return Err(FeedError::UnsupportedDocument);
                    }
                    root = Some(name.clone());
                }
                if stack.len() >= limits.depth {
                    return Err(FeedError::Limit);
                }
                let tag = local(&name).to_ascii_lowercase();
                if tag == "item" || tag == "entry" {
                    if item.is_some() {
                        return Err(FeedError::InvalidXml("nested feed item"));
                    }
                    if result.items.len() + result.unsupported_items >= limits.items {
                        return Err(FeedError::Limit);
                    }
                    item = Some(Item::new());
                }
                if let Some(current) = &mut item {
                    if tag == "enclosure" {
                        if let Some(url) = attributes.get("url") {
                            bounded_set(&mut current.enclosure, url, limits.field_bytes)?;
                        }
                    } else if let ("link", Some(url)) = (tag.as_str(), attributes.get("href")) {
                        let enclosure = attributes.get("rel").is_some_and(|rel| rel == "enclosure");
                        bounded_set(
                            if enclosure {
                                &mut current.enclosure
                            } else {
                                &mut current.link
                            },
                            url,
                            limits.field_bytes,
                        )?;
                    }
                }
                stack.push(name.clone());
                if empty {
                    finish(&name, &mut stack, &mut item, &mut result)?;
                    if stack.is_empty() {
                        closed_root = true;
                    }
                }
            }
            Token::End(name) => {
                finish(&name, &mut stack, &mut item, &mut result)?;
                if stack.is_empty() {
                    closed_root = true;
                }
            }
            Token::Text(text) => {
                if stack.is_empty() && !text.trim().is_empty() {
                    return Err(FeedError::InvalidXml("text outside root"));
                }
                if let (Some(current), Some(tag)) = (&mut item, stack.last()) {
                    let target = match local(tag).to_ascii_lowercase().as_str() {
                        "title" => Some(&mut current.title),
                        "link" => Some(&mut current.link),
                        "guid" | "id" => Some(&mut current.id),
                        "pubdate" | "published" | "updated" => Some(&mut current.published),
                        _ => None,
                    };
                    if let Some(target) = target {
                        if target.len() + text.len() > limits.field_bytes {
                            return Err(FeedError::Limit);
                        }
                        target.push_str(&text);
                    }
                }
            }
        }
    }
    if root.is_none() || !stack.is_empty() || item.is_some() {
        return Err(FeedError::InvalidXml("incomplete document"));
    }
    Ok(result)
}

fn bounded_set(target: &mut String, value: &str, maximum: usize) -> Result<(), FeedError> {
    if value.len() > maximum {
        return Err(FeedError::Limit);
    }
    *target = value.to_owned();
    Ok(())
}
fn finish(
    name: &str,
    stack: &mut Vec<String>,
    item: &mut Option<Item>,
    document: &mut FeedDocument,
) -> Result<(), FeedError> {
    if stack.pop().as_deref() != Some(name) {
        return Err(FeedError::InvalidXml("mismatched tag"));
    }
    if matches!(local(name).to_ascii_lowercase().as_str(), "item" | "entry") {
        let current = item.take().ok_or(FeedError::InvalidXml("unmatched item"))?;
        let link = if current.enclosure.trim().is_empty() {
            current.link.trim()
        } else {
            current.enclosure.trim()
        };
        if !(link.starts_with("https://")
            || link.starts_with("http://")
            || link.starts_with("magnet:?"))
            || link.chars().any(|ch| ch.is_control())
        {
            document.unsupported_items += 1;
        } else {
            document.items.push(FeedItem {
                id: if current.id.trim().is_empty() {
                    link.to_owned()
                } else {
                    current.id.trim().to_owned()
                },
                title: current.title.trim().to_owned(),
                download_url: link.to_owned(),
                published_text: if current.published.trim().is_empty() {
                    None
                } else {
                    Some(current.published.trim().to_owned())
                },
            });
        }
    }
    Ok(())
}

fn tokenize(input: &str, maximum_nodes: usize) -> Result<Vec<Token>, FeedError> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < input.len() {
        if tokens.len() >= maximum_nodes {
            return Err(FeedError::Limit);
        }
        let remaining = &input[at..];
        if let Some(comment) = remaining.strip_prefix("<!--") {
            let end = comment
                .find("-->")
                .ok_or(FeedError::InvalidXml("comment"))?;
            if comment[..end].contains("--") {
                return Err(FeedError::InvalidXml("comment"));
            }
            at += 4 + end + 3;
        } else if remaining.starts_with("<?") {
            at += remaining
                .find("?>")
                .ok_or(FeedError::InvalidXml("processing instruction"))?
                + 2;
        } else if remaining.starts_with("<![CDATA[") {
            let end = remaining
                .find("]]>")
                .ok_or(FeedError::InvalidXml("CDATA"))?;
            tokens.push(Token::Text(remaining[9..end].to_owned()));
            at += end + 3;
        } else if remaining.starts_with("<!") {
            return Err(FeedError::InvalidXml("DTD/entities forbidden"));
        } else if remaining.starts_with('<') {
            let mut end = None;
            let mut quote = None;
            for (index, ch) in remaining.char_indices().skip(1) {
                if let Some(expected) = quote {
                    if ch == expected {
                        quote = None;
                    }
                } else if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                } else if ch == '>' {
                    end = Some(index);
                    break;
                } else if ch == '<' {
                    return Err(FeedError::InvalidXml("nested tag opening"));
                }
            }
            let end = end.ok_or(FeedError::InvalidXml("unterminated tag"))?;
            let content = remaining[1..end].trim();
            if let Some(name) = content.strip_prefix('/') {
                if !valid_name(name) {
                    return Err(FeedError::InvalidXml("end tag"));
                }
                tokens.push(Token::End(name.to_owned()));
            } else {
                let empty = content.ends_with('/');
                let content = if empty {
                    content[..content.len() - 1].trim_end()
                } else {
                    content
                };
                let split = content.find(char::is_whitespace).unwrap_or(content.len());
                let name = &content[..split];
                if !valid_name(name) {
                    return Err(FeedError::InvalidXml("start tag"));
                }
                let attributes = attributes(&content[split..])?;
                tokens.push(Token::Start(name.to_owned(), attributes, empty));
            }
            at += end + 1;
        } else {
            let end = remaining.find('<').unwrap_or(remaining.len());
            tokens.push(Token::Text(decode_entities(&remaining[..end])?));
            at += end;
        }
    }
    Ok(tokens)
}
fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.'))
}
fn attributes(mut input: &str) -> Result<BTreeMap<String, String>, FeedError> {
    let mut values = BTreeMap::new();
    while !input.trim_start().is_empty() {
        if values.len() >= 64 {
            return Err(FeedError::Limit);
        }
        input = input.trim_start();
        let split = input
            .find(|ch: char| ch.is_whitespace() || ch == '=')
            .ok_or(FeedError::InvalidXml("attribute"))?;
        let key = &input[..split];
        if !valid_name(key) {
            return Err(FeedError::InvalidXml("attribute name"));
        }
        input = input[split..]
            .trim_start()
            .strip_prefix('=')
            .ok_or(FeedError::InvalidXml("attribute equals"))?
            .trim_start();
        let quote = input
            .chars()
            .next()
            .ok_or(FeedError::InvalidXml("attribute quote"))?;
        if quote != '\'' && quote != '"' {
            return Err(FeedError::InvalidXml("attribute quote"));
        }
        input = &input[1..];
        let end = input
            .find(quote)
            .ok_or(FeedError::InvalidXml("attribute terminator"))?;
        if input[..end].contains('<') {
            return Err(FeedError::InvalidXml("attribute value"));
        }
        if values
            .insert(key.to_owned(), decode_entities(&input[..end])?)
            .is_some()
        {
            return Err(FeedError::InvalidXml("duplicate attribute"));
        }
        input = &input[end + 1..];
        if !input.is_empty() && !input.starts_with(char::is_whitespace) {
            return Err(FeedError::InvalidXml("attribute separator"));
        }
    }
    Ok(values)
}
fn decode_entities(input: &str) -> Result<String, FeedError> {
    let mut out = String::new();
    let mut rest = input;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index + 1..];
        let end = rest.find(';').ok_or(FeedError::InvalidXml("entity"))?;
        let entity = &rest[..end];
        let ch = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let value = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(decimal) = entity.strip_prefix('#') {
                    decimal.parse().ok()
                } else {
                    None
                };
                value
                    .and_then(char::from_u32)
                    .filter(|ch| !ch.is_control() || matches!(ch, '\t' | '\r' | '\n'))
                    .ok_or(FeedError::InvalidXml("unsupported entity"))?
            }
        };
        out.push(ch);
        rest = &rest[end + 1..];
    }
    if rest
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
    {
        return Err(FeedError::InvalidXml("control character"));
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rss_and_atom_choose_enclosures_and_decode_entities() {
        let rss = "\u{feff}<?xml version='1.0'?><!--fixture--><rss><channel><item><title>Linux &amp; Tools</title><link>https://example.test/page</link><enclosure url='https://example.test/a.torrent?a=1&amp;b=2'/><guid>id1</guid></item></channel></rss>";
        let parsed = parse(rss, FeedLimits::default()).unwrap();
        assert_eq!(parsed.items[0].title, "Linux & Tools");
        assert_eq!(
            parsed.items[0].download_url,
            "https://example.test/a.torrent?a=1&b=2"
        );
        let atom = "<feed xmlns='urn:atom'><entry><id>2</id><title><![CDATA[ISO <test>]]></title><link rel='enclosure' href='magnet:?xt=urn:btih:abc'/></entry></feed>";
        let parsed = parse(atom, FeedLimits::default()).unwrap();
        assert_eq!(parsed.items[0].title, "ISO <test>");
        assert!(parsed.items[0].download_url.starts_with("magnet:"));
    }
    #[test]
    fn hostile_xml_and_resource_exhaustion_are_rejected() {
        for xml in [
            "<!DOCTYPE rss [<!ENTITY x SYSTEM 'file:///secret'>]><rss/>",
            "<rss><item></rss>",
            "<rss/><rss/>",
            "<rss>&unknown;</rss>",
            "<rss a='1'a='2'/>",
        ] {
            assert!(parse(xml, FeedLimits::default()).is_err(), "{xml}");
        }
        let xml = "<rss><item><link>https://example.test/a</link></item><item><link>https://example.test/b</link></item></rss>";
        assert_eq!(
            parse(
                xml,
                FeedLimits {
                    items: 1,
                    ..Default::default()
                }
            ),
            Err(FeedError::Limit)
        );
        assert_eq!(
            parse(
                "<rss><a><b/></a></rss>",
                FeedLimits {
                    depth: 2,
                    ..Default::default()
                }
            ),
            Err(FeedError::Limit)
        );
    }
}
