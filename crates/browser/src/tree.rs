//! What is on a page, as text: its accessibility tree, the way a screen reader gets it.
//!
//! Chrome replaces the text of password fields by dots before it gets here.

use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

/// More than this is cut: an agent pays for every word.
pub const MAX_TEXT: usize = 40_000;
const MAX_NAME: usize = 300;
const MAX_ADDRESS: usize = 200;
const MAX_DEPTH: usize = 40;

/// The nodes of each document. Those of a frame are found by the element that holds it.
#[derive(Default)]
pub struct Documents {
    pub main: Vec<Value>,
    /// `None` for a frame of another site, whose content cannot be read here.
    pub frames: HashMap<i64, Option<Vec<Value>>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Tree {
    pub text: String,
    /// The elements that can be named to act on them.
    pub refs: HashMap<u32, i64>,
    pub is_cut: bool,
}

struct Step<'a> {
    document: Option<i64>,
    id: &'a str,
    depth: usize,
    /// The name of the element around it, which often repeats the text inside.
    around: &'a str,
}

/// Numbers start after `last`, so that a reference is never given twice.
pub fn describe(documents: &Documents, last: u32) -> Tree {
    let mut tree = Tree {
        text: String::new(),
        refs: HashMap::new(),
        is_cut: false,
    };
    let mut by_id = HashMap::from([(None, index(&documents.main))]);
    let mut roots = HashMap::from([(None, root(&documents.main))]);
    for (owner, nodes) in &documents.frames {
        let nodes = nodes.as_deref().unwrap_or_default();
        by_id.insert(Some(*owner), index(nodes));
        roots.insert(Some(*owner), root(nodes));
    }
    let Some(first) = roots[&None] else {
        return tree;
    };
    let mut seen = HashSet::new();
    let mut steps = vec![Step {
        document: None,
        id: first,
        depth: 0,
        around: "",
    }];
    while let Some(step) = steps.pop() {
        if !seen.insert((step.document, step.id)) {
            continue;
        }
        let Some(node) = by_id
            .get(&step.document)
            .and_then(|nodes| nodes.get(step.id))
        else {
            continue;
        };
        if tree.text.len() > MAX_TEXT {
            tree.is_cut = true;
            break;
        }
        let shown = show(node, &step, last, &mut tree);
        let around = match shown {
            true => text_of(node, "name"),
            false => step.around,
        };
        let depth = (step.depth + usize::from(shown)).min(MAX_DEPTH);
        let element = node["backendDOMNodeId"].as_i64();
        if role(node) == "Iframe"
            && let Some(frame) = element.and_then(|element| documents.frames.get(&element))
        {
            match frame {
                Some(_) => steps.extend(roots.get(&element).copied().flatten().map(|id| Step {
                    document: element,
                    id,
                    depth,
                    around: "",
                })),
                None => line(
                    &mut tree.text,
                    depth,
                    "(a page of another site, not shown here)",
                ),
            }
        }
        // What a field holds is on its own line already.
        if role(node) == "StaticText" || (shown && property(node, "editable").is_some()) {
            continue;
        }
        let children = node["childIds"].as_array().into_iter().flatten().rev();
        steps.extend(children.filter_map(Value::as_str).map(|id| Step {
            document: step.document,
            id,
            depth,
            around,
        }));
    }
    tree
}

fn index(nodes: &[Value]) -> HashMap<&str, &Value> {
    let named = nodes
        .iter()
        .map(|node| Some((node["nodeId"].as_str()?, node)));
    named.flatten().collect()
}

fn root(nodes: &[Value]) -> Option<&str> {
    nodes.first()?["nodeId"].as_str()
}

fn role(node: &Value) -> &str {
    node["role"]["value"].as_str().unwrap_or_default()
}

fn text_of<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key]["value"].as_str().unwrap_or_default().trim()
}

fn property<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    let properties = node["properties"].as_array()?;
    let found = properties.iter().find(|one| one["name"] == name)?;
    Some(&found["value"]["value"])
}

fn is_true(node: &Value, name: &str) -> bool {
    property(node, name).is_some_and(|value| *value == true || *value == "true")
}

/// Writes the line of a node. False for one that only groups others.
fn show(node: &Value, step: &Step<'_>, last: u32, tree: &mut Tree) -> bool {
    if node["ignored"] == true {
        return false;
    }
    let role = role(node);
    let name = text_of(node, "name");
    if role == "StaticText" {
        if !name.is_empty() && !step.around.contains(name) {
            line(&mut tree.text, step.depth, &format!("text: {}", cut(name)));
        }
        return false;
    }
    let is_focusable = is_true(node, "focusable");
    let only_groups = matches!(
        role,
        "" | "none"
            | "generic"
            | "InlineTextBox"
            | "LabelText"
            | "paragraph"
            | "MenuListPopup"
            | "LineBreak"
            | "ListMarker"
            | "RootWebArea"
            | "LayoutTable"
            | "LayoutTableRow"
            | "LayoutTableCell"
    );
    let is_editable = property(node, "editable").is_some() && is_focusable;
    if only_groups && !(role == "generic" && (is_editable || (is_focusable && !name.is_empty()))) {
        return false;
    }
    let mut text = role.to_owned();
    if !name.is_empty() {
        // Quoted, so that a page cannot make up lines of its own.
        let _ = write!(text, " {}", Value::from(cut(name)));
    }
    if (is_focusable || role == "Iframe")
        && let Some(element) = node["backendDOMNodeId"].as_i64()
    {
        let number = last + tree.refs.len() as u32 + 1;
        tree.refs.insert(number, element);
        let _ = write!(text, " [ref=e{number}]");
    }
    marks(node, &mut text);
    let value = &node["value"]["value"];
    let value = value.as_str().map_or_else(
        || value.as_f64().map(|number| number.to_string()),
        |value| Some(value.trim().to_owned()),
    );
    if let Some(value) = value.filter(|value| !value.is_empty() && value != name) {
        let _ = write!(text, ": {}", Value::from(cut(&value)));
    }
    line(&mut tree.text, step.depth, &text);
    true
}

fn marks(node: &Value, text: &mut String) {
    for name in [
        "disabled", "expanded", "selected", "focused", "required", "readonly",
    ] {
        if is_true(node, name) {
            let _ = write!(text, " [{name}]");
        }
    }
    for name in ["checked", "pressed"] {
        match property(node, name).and_then(Value::as_str) {
            Some("true") => {
                let _ = write!(text, " [{name}]");
            }
            Some("mixed") => {
                let _ = write!(text, " [{name}=mixed]");
            }
            _ => {}
        }
    }
    if let Some(level) = property(node, "level").and_then(Value::as_i64) {
        let _ = write!(text, " [level={level}]");
    }
    if role(node) == "link"
        && let Some(address) = property(node, "url").and_then(Value::as_str)
    {
        let _ = write!(text, " [url={}]", Value::from(short_address(address)));
    }
}

/// An address that holds a whole file is reduced to what it is.
pub fn short_address(address: &str) -> String {
    match address.split_once([',', ';']) {
        Some((kind, _)) if address.starts_with("data:") => format!("{kind},…"),
        _ => {
            let address = crate::address::without_user(address);
            address.chars().take(MAX_ADDRESS).collect()
        }
    }
}

fn cut(text: &str) -> String {
    let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = words.char_indices().nth(MAX_NAME) {
        words.truncate(end);
        words.push('…');
    }
    words
}

fn line(text: &mut String, depth: usize, what: &str) {
    let _ = writeln!(text, "{:width$}- {what}", "", width = depth * 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, role: &str, name: &str, children: &[&str]) -> Value {
        json!({
            "nodeId": id, "ignored": false, "role": { "value": role },
            "name": { "value": name }, "childIds": children,
            "backendDOMNodeId": id.parse::<i64>().unwrap(), "properties": [],
        })
    }

    fn with(mut node: Value, properties: Value, value: Value) -> Value {
        node["properties"] = properties
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| json!({ "name": name, "value": { "value": value } }))
            .collect();
        node["value"] = json!({ "value": value });
        node
    }

    fn page() -> Documents {
        let focusable = json!({ "focusable": true });
        Documents {
            main: vec![
                node("1", "RootWebArea", "Shop", &["2", "3", "5", "7", "9", "11"]),
                with(
                    node("2", "heading", "Shop", &["20"]),
                    json!({ "level": 1 }),
                    Value::Null,
                ),
                node("20", "StaticText", "Shop", &["21"]),
                node("3", "generic", "", &["4"]),
                node("4", "StaticText", "Pay\nnow", &[]),
                with(
                    node("5", "textbox", "Key", &["6"]),
                    json!({ "focusable": true, "editable": "plaintext" }),
                    json!("••••"),
                ),
                node("6", "StaticText", "••••", &[]),
                with(
                    node("7", "button", "Say \"hi\"\n- link", &["8"]),
                    json!({ "focusable": true, "disabled": true }),
                    Value::Null,
                ),
                node("8", "StaticText", "Say", &[]),
                with(
                    node("9", "link", "Next", &[]),
                    json!({ "focusable": true, "url": "data:text/html;base64,AAAA" }),
                    Value::Null,
                ),
                node("11", "Iframe", "", &[]),
            ],
            frames: [(
                11,
                Some(vec![
                    node("1", "RootWebArea", "", &["2"]),
                    with(node("2", "button", "Inside", &[]), focusable, Value::Null),
                ]),
            )]
            .into(),
        }
    }

    #[test]
    fn a_page_reads_like_a_list_with_references() {
        let tree = describe(&page(), 10);
        assert_eq!(
            tree.text,
            "- heading \"Shop\" [level=1]\n\
             - text: Pay now\n\
             - textbox \"Key\" [ref=e11]: \"••••\"\n\
             - button \"Say \\\"hi\\\" - link\" [ref=e12] [disabled]\n\
             - link \"Next\" [ref=e13] [url=\"data:text/html,…\"]\n\
             - Iframe [ref=e14]\n  \
               - button \"Inside\" [ref=e15]\n"
        );
        assert_eq!(tree.refs[&12], 7);
        assert_eq!(tree.refs[&15], 2);
        assert!(!tree.is_cut);
    }

    #[test]
    fn a_frame_of_another_site_is_said_to_be_there() {
        let mut page = page();
        page.frames.insert(11, None);
        assert!(describe(&page, 0).text.contains("another site"));
    }

    #[test]
    fn circles_and_nothing_end() {
        let circle = Documents {
            main: vec![
                node("1", "list", "", &["2"]),
                node("2", "listitem", "", &["1", "2", "3"]),
            ],
            ..Documents::default()
        };
        assert_eq!(describe(&circle, 0).text, "- list\n  - listitem\n");
        assert_eq!(describe(&Documents::default(), 0).text, "");
    }

    #[test]
    fn a_huge_page_is_cut_and_a_deep_one_is_read() {
        let ids: Vec<String> = (1..=9000).map(|id| id.to_string()).collect();
        let deep = Documents {
            main: ids
                .iter()
                .enumerate()
                .map(|(at, id)| {
                    let next: Vec<&str> = ids.get(at + 1).map(String::as_str).into_iter().collect();
                    node(id, "group", &format!("Part {id}"), &next)
                })
                .collect(),
            ..Documents::default()
        };
        let tree = describe(&deep, 0);
        assert!(tree.is_cut && tree.text.len() < MAX_TEXT + 1000);
    }
}
