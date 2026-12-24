//! Keeps single rows small enough to store, send and render.

use rustycrew_proto::*;
use serde_json::Value;

/// Most bytes of tool output kept.
pub(super) const OUTPUT: usize = 64 * 1024;
/// Most bytes of one text inside a tool's input.
const INPUT_TEXT: usize = 16 * 1024;
/// Most bytes of one file's patch. A cut patch would be a wrong one, so it goes entirely.
const PATCH: usize = 256 * 1024;
const CUT: &str = "\n[… cut …]\n";

/// Keeps the beginning and, mostly, the end: that is where commands say what failed.
/// `None` when `text` is short enough.
pub(super) fn cut_middle(text: &str, limit: usize) -> Option<String> {
    if text.len() <= limit {
        return None;
    }
    let head = text.floor_char_boundary(limit / 4);
    let tail = text.ceil_char_boundary(text.len() - limit * 3 / 4);
    Some([&text[..head], CUT, &text[tail..]].concat())
}

/// Shortens what a command printed. Returns whether something was cut.
pub(super) fn output(body: &mut ItemBody) -> bool {
    let printed = match body {
        ItemBody::Tool(call) => &mut call.output,
        ItemBody::Setup { output, .. } => output,
        _ => return false,
    };
    let Some(short) = cut_middle(printed, OUTPUT) else {
        return false;
    };
    *printed = short;
    if let ItemBody::Tool(call) = body {
        call.output_truncated = true;
    }
    true
}

pub(super) fn body(body: &mut ItemBody) {
    output(body);
    if let ItemBody::Tool(call) = body {
        input(&mut call.input);
        for change in &mut call.changes {
            change.patch.take_if(|patch| patch.len() > PATCH);
        }
    }
}

fn input(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Some(short) = cut_middle(text, INPUT_TEXT) {
                *text = short;
            }
        }
        Value::Array(values) => values.iter_mut().for_each(input),
        Value::Object(fields) => fields.values_mut().for_each(input),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_goes_between_characters() {
        assert_eq!(cut_middle("", 8), None);
        assert_eq!(cut_middle("12345678", 8), None);
        assert_eq!(
            cut_middle("123456789", 8),
            Some(format!("12{CUT}456789")),
            "one byte over"
        );
        // Both cuts fall inside a two-byte character.
        let text = "1é345é78";
        assert_eq!(text.len(), 10);
        assert_eq!(cut_middle(text, 8), Some(format!("1{CUT}45é78")));
        let text = "éééééé";
        assert_eq!(cut_middle(text, 4), Some(format!("{CUT}é")));
    }

    #[test]
    fn nested_input_and_large_patches() {
        let long = "x".repeat(INPUT_TEXT + 1);
        let mut value = serde_json::json!({ "a": [long, 1], "b": "short" });
        input(&mut value);
        assert!(value["a"][0].as_str().unwrap().contains(CUT));
        assert_eq!((&value["a"][1], &value["b"]), (&1.into(), &"short".into()));
    }
}
