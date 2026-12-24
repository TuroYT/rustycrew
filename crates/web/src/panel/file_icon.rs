//! The coloured mark of a file, after its name. Styles: `styles/files.css`.

use super::split_path;
use crate::ui::{Glyph, Icon};
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Letters(&'static str),
    Glyph(Icon),
}

/// What is drawn, and the name of its colour in the styles.
type Mark = (Shape, &'static str);

const UNKNOWN: Mark = (Shape::Glyph(Icon::File), "grey");

/// Files known by their whole name, in lower case.
fn by_name(name: &str) -> Option<Mark> {
    Some(match name {
        "dockerfile" | "containerfile" => (Shape::Letters("DK"), "blue"),
        "makefile" | "justfile" => (Shape::Glyph(Icon::Hammer), "orange"),
        "cargo.toml" | "cargo.lock" => (Shape::Letters("RS"), "orange"),
        "package.json" | "package-lock.json" => (Shape::Letters("N"), "red"),
        "license" | "license.md" | "license.txt" => (Shape::Glyph(Icon::Shield), "yellow"),
        ".gitignore" | ".gitattributes" | ".gitmodules" => {
            (Shape::Glyph(Icon::GitBranch), "orange")
        }
        _ if name == ".env" || name.starts_with(".env.") => (Shape::Glyph(Icon::Lock), "yellow"),
        _ => return None,
    })
}

fn by_extension(extension: &str) -> Mark {
    let letters = |text, colour| (Shape::Letters(text), colour);
    let glyph = |icon, colour| (Shape::Glyph(icon), colour);
    match extension {
        "rs" => letters("RS", "orange"),
        "ts" | "mts" | "cts" => letters("TS", "blue"),
        "tsx" | "jsx" => letters("RX", "cyan"),
        "js" | "mjs" | "cjs" => letters("JS", "yellow"),
        "json" | "jsonc" | "json5" | "jsonl" => letters("{}", "orange"),
        "md" | "mdx" | "markdown" => letters("M", "green"),
        "html" | "htm" => letters("<>", "orange"),
        "css" => letters("#", "purple"),
        "scss" | "sass" | "less" => letters("#", "pink"),
        "py" | "pyi" | "ipynb" => letters("PY", "blue"),
        "go" => letters("GO", "cyan"),
        "rb" => letters("RB", "red"),
        "java" => letters("J", "red"),
        "kt" | "kts" => letters("K", "purple"),
        "swift" => letters("SW", "orange"),
        "c" | "h" => letters("C", "blue"),
        "cpp" | "cc" | "cxx" | "hpp" => letters("C+", "blue"),
        "cs" => letters("C#", "purple"),
        "php" => letters("P", "purple"),
        "lua" => letters("L", "blue"),
        "zig" => letters("Z", "orange"),
        "vue" => letters("V", "green"),
        "svelte" => letters("S", "red"),
        "astro" => letters("A", "pink"),
        "wasm" | "wat" => letters("W", "purple"),
        "tf" | "hcl" => letters("T", "purple"),
        "graphql" | "gql" => letters("GQ", "pink"),
        "yml" | "yaml" => letters("Y", "red"),
        "toml" | "ini" | "cfg" | "conf" => glyph(Icon::Settings, "grey"),
        "sh" | "bash" | "zsh" | "fish" | "ps1" => glyph(Icon::Terminal, "green"),
        "sql" | "db" | "sqlite" => glyph(Icon::Server, "pink"),
        "csv" | "tsv" | "xls" | "xlsx" => glyph(Icon::Rows3, "cyan"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "ico" | "bmp" => {
            glyph(Icon::Image, "pink")
        }
        "svg" => glyph(Icon::Image, "orange"),
        "zip" | "gz" | "tar" | "xz" | "7z" | "zst" => glyph(Icon::Archive, "orange"),
        "lock" => glyph(Icon::Lock, "grey"),
        _ => UNKNOWN,
    }
}

fn mark(path: &str) -> Mark {
    let name = split_path(path).1.to_lowercase();
    by_name(&name).unwrap_or_else(|| {
        // The name of `.bashrc` is no extension.
        let extension = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty());
        extension.map_or(UNKNOWN, |(_, extension)| by_extension(extension))
    })
}

/// It takes the size of icons around it.
#[component]
pub fn FileIcon<'a>(path: &'a str) -> impl IntoView + use<> {
    let (shape, colour) = mark(path);
    let class = format!("file-icon file-{colour}");
    match shape {
        Shape::Glyph(icon) => view! { <span class=class><Glyph icon/></span> }.into_any(),
        Shape::Letters(text) => view! {
            <svg class=format!("icon {class}") viewBox="0 0 16 16" aria-hidden="true">
                <text x="8" y="8.5" text-anchor="middle" dominant-baseline="central">{text}</text>
            </svg>
        }
        .into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_known_by_name_then_by_extension() {
        assert_eq!(mark("src/Main.RS"), (Shape::Letters("RS"), "orange"));
        assert_eq!(mark("a/Dockerfile").0, Shape::Letters("DK"));
        assert_eq!(mark("package.json").1, "red");
        assert_eq!(mark("tsconfig.json").0, Shape::Letters("{}"));
        assert_eq!(mark(".env.local").0, Shape::Glyph(Icon::Lock));
        for unknown in ["", "README", ".bashrc", ".rs", "a.", "dir.rs/", "x.é"] {
            assert_eq!(mark(unknown), UNKNOWN, "{unknown}");
        }
    }
}
