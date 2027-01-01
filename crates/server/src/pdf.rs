//! PDF files of a workspace, drawn here into pictures of their pages: every client can show
//! them, the Android app and Connect included, and no reader ever runs what a PDF carries.

use crate::{
    api::{files, invalid},
    util::internal,
};
use hayro::{
    RenderCache, RenderSettings, hayro_interpret::InterpreterSettings, hayro_syntax::Pdf,
    vello_cpu::color::palette::css::WHITE,
};
use rustycrew_proto::{ErrorCode, RpcError};
use std::{fs::File, io::Read, path::Path, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

/// A larger file is not read.
const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Widths of a page in pixels, whatever is asked.
const WIDTHS: std::ops::RangeInclusive<u32> = 200..=2400;
/// Pixels of a page at most, and of one of its sides.
const MAX_PIXELS: f32 = 8_000_000.0;
const MAX_SIDE: f32 = 12_000.0;
const PATIENCE: Duration = Duration::from_secs(30);
/// Pages drawn at once: each can take a core and a few hundred megabytes.
static DRAWING: Semaphore = Semaphore::const_new(2);

const DAMAGED: &str = "This PDF is damaged, or uses something that cannot be drawn here.";

/// A file of the workspace that its first bytes prove to be a PDF, opened at its start.
pub fn open(root: &Path, path: &str) -> Result<(File, u64, u64), RpcError> {
    // The same guards as for pictures: inside the workspace, and a regular file.
    let (mut file, info) = files::open_media(root, path)?;
    let mut head = [0; 5];
    let read = file.read_exact(&mut head);
    if read.is_err() || &head != b"%PDF-" {
        return Err(invalid("This file is not a PDF."));
    }
    std::io::Seek::rewind(&mut file).map_err(internal)?;
    Ok((file, info.size, info.modified))
}

/// The bytes of a PDF that is small enough to be drawn.
pub fn read(root: &Path, path: &str) -> Result<(Vec<u8>, u64, u64), RpcError> {
    let (file, size, modified) = open(root, path)?;
    let mut bytes = Vec::new();
    // It may have grown since its size was told.
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(internal)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid(format!(
            "This PDF is larger than {} MB, too large to show. Save it to read it.",
            MAX_BYTES / 1024 / 1024
        )));
    }
    Ok((bytes, size, modified))
}

fn load(bytes: Vec<u8>) -> Result<Pdf, RpcError> {
    Pdf::new(Arc::new(bytes)).map_err(|error| match error {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => {
            invalid("This PDF is protected by a password.")
        }
        hayro::hayro_syntax::LoadPdfError::Invalid => invalid(DAMAGED),
    })
}

pub fn pages(bytes: Vec<u8>) -> Result<u32, RpcError> {
    match load(bytes)?.pages().len() {
        0 => Err(invalid(DAMAGED)),
        pages => Ok(u32::try_from(pages).unwrap_or(u32::MAX)),
    }
}

/// How much a page of `width` by `height` points is enlarged to be `wanted` pixels wide.
fn scale(width: f32, height: f32, wanted: u32) -> Option<f32> {
    if !(width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0) {
        return None;
    }
    let wanted = wanted.clamp(*WIDTHS.start(), *WIDTHS.end()) as f32;
    let scale = (wanted / width)
        .min((MAX_PIXELS / (width * height)).sqrt())
        .min(MAX_SIDE / width.max(height));
    // A page that would be less than a pixel wide or high is none.
    (width * scale >= 1.0 && height * scale >= 1.0).then_some(scale)
}

/// The page `number`, counted from 1, as a PNG on white paper.
pub fn draw(bytes: Vec<u8>, number: u32, width: u32) -> Result<Vec<u8>, RpcError> {
    let pdf = load(bytes)?;
    let page = (number as usize)
        .checked_sub(1)
        .and_then(|at| pdf.pages().get(at))
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, "This PDF has no such page."))?;
    let (w, h) = page.render_dimensions();
    let scale = scale(w, h, width).ok_or_else(|| invalid(DAMAGED))?;
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    pixmap.into_png().map_err(internal)
}

/// Runs work on a PDF apart, a few at a time. A file that makes the reader panic or take too
/// long gives an error; its work keeps its place until it ends, so that such files cannot
/// pile up.
pub async fn apart<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, RpcError> + Send + 'static,
) -> Result<T, RpcError> {
    let slow = || {
        RpcError::new(
            ErrorCode::External,
            "This PDF takes too long to draw. Try again.",
        )
    };
    let permit = tokio::time::timeout(PATIENCE, DRAWING.acquire())
        .await
        .map_err(|_| slow())?
        .map_err(internal)?;
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    });
    match tokio::time::timeout(PATIENCE, task).await {
        Ok(Ok(done)) => done,
        Ok(Err(_)) => Err(invalid(DAMAGED)),
        Err(_) => Err(slow()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A PDF of `pages` pages of 200 by 100 points, each with a black square.
    pub fn sample(pages: usize) -> Vec<u8> {
        let content = "0 0 0 rg 10 10 50 50 re f";
        let kids: String = (0..pages).map(|at| format!("{} 0 R ", 4 + at)).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ];
        for _ in 0..pages {
            objects.push(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 3 0 R >>"
                    .to_owned(),
            );
        }
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut at = Vec::new();
        for (number, object) in objects.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", number + 1).bytes());
        }
        let table = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in at {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        out
    }

    /// Width and height written in the header of a PNG.
    fn size(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[1..4], b"PNG");
        let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        (number(16), number(20))
    }

    #[test]
    fn pages_are_counted_and_drawn_within_limits() {
        assert_eq!(pages(sample(1)).unwrap(), 1);
        assert_eq!(pages(sample(3)).unwrap(), 3);
        assert_eq!(size(&draw(sample(1), 1, 400).unwrap()), (400, 200));
        // Whatever is asked, the width stays within bounds.
        assert_eq!(size(&draw(sample(1), 1, 0).unwrap()), (200, 100));
        assert_eq!(size(&draw(sample(1), 1, u32::MAX).unwrap()), (2400, 1200));
        for number in [0, 4, u32::MAX] {
            let error = draw(sample(3), number, 400).unwrap_err();
            assert_eq!(error.code, ErrorCode::NotFound, "{number}");
        }
        draw(sample(3), 3, 400).unwrap();
    }

    #[test]
    fn huge_and_empty_pages_are_bounded() {
        let pixels = |w: f32, h: f32| {
            let scale = scale(w, h, 2400).unwrap();
            (w * scale) * (h * scale)
        };
        assert!(pixels(600.0, 100_000.0) <= MAX_PIXELS);
        assert!(scale(10.0, 10_000.0, 2400).unwrap() * 10_000.0 <= MAX_SIDE);
        for (w, h) in [
            (0.0, 10.0),
            (10.0, 0.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
            (1.0, 1e9),
        ] {
            assert_eq!(scale(w, h, 800), None, "{w} {h}");
        }
    }

    #[test]
    fn what_is_not_a_pdf_of_the_workspace_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("w");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(folder.path().join("out.pdf"), sample(1)).unwrap();
        std::fs::write(root.join("a.pdf"), sample(1)).unwrap();
        std::fs::write(root.join("page.pdf"), "<html>").unwrap();
        std::fs::write(root.join("empty.pdf"), "").unwrap();
        std::fs::write(root.join("cut.pdf"), "%PDF-").unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        read(&root, "a.pdf").unwrap();
        for path in ["../out.pdf", "page.pdf", "empty.pdf", "none.pdf", "."] {
            assert!(read(&root, path).is_err(), "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../out.pdf", root.join("link.pdf")).unwrap();
            assert!(read(&root, "link.pdf").is_err());
        }
        assert!(pages(read(&root, "cut.pdf").unwrap().0).is_err());
    }

    #[tokio::test]
    async fn a_reader_that_panics_gives_an_error() {
        let failed = apart(|| -> Result<(), RpcError> { panic!("bad file") }).await;
        assert_eq!(failed.unwrap_err().message, DAMAGED);
        assert_eq!(apart(|| Ok(1)).await.unwrap(), 1);
    }
}
