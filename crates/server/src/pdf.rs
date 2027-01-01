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
use rustycrew_platform::group::{self, Console};
use rustycrew_proto::{ErrorCode, RpcError};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
};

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

/// The hidden first argument that makes the program draw one thing and end.
const WORKER: &str = "__pdf-worker";
/// Before what the worker answers, so that nothing else printed is taken for it.
const ANSWER: &[u8] = b"\0rustycrew-pdf\0";
/// What the worker may take. Unix counts the address space, with the program and its
/// libraries; Windows what is committed.
const MEMORY: u64 = if cfg!(windows) { 1 << 30 } else { 2 << 30 };
const TOO_MUCH: &str = "This PDF is damaged, or needs too much memory or time to be drawn.";
/// Files that stopped a worker are not given to another until they change.
const REMEMBERED: usize = 64;
static FAILED: Mutex<VecDeque<(PathBuf, u64, u64)>> = Mutex::new(VecDeque::new());

#[derive(Clone, Copy, Debug)]
pub enum Job {
    /// The number of pages, as four bytes.
    Info,
    /// The page of that number, as a PNG of that width.
    Page(u32, u32),
    #[cfg(test)]
    Sleep,
    #[cfg(test)]
    Hog,
}

impl Job {
    fn words(self) -> Vec<String> {
        match self {
            Self::Info => vec!["info".into()],
            Self::Page(page, width) => vec!["page".into(), page.to_string(), width.to_string()],
            #[cfg(test)]
            Self::Sleep => vec!["sleep".into()],
            #[cfg(test)]
            Self::Hog => vec!["hog".into()],
        }
    }

    fn of(words: &[String]) -> Option<Self> {
        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["info"] => Some(Self::Info),
            ["page", page, width] => Some(Self::Page(page.parse().ok()?, width.parse().ok()?)),
            #[cfg(test)]
            ["sleep"] => Some(Self::Sleep),
            #[cfg(test)]
            ["hog"] => Some(Self::Hog),
            _ => None,
        }
    }

    fn work(self, bytes: Vec<u8>) -> Result<Vec<u8>, RpcError> {
        match self {
            Self::Info => pages(bytes).map(|pages| pages.to_be_bytes().to_vec()),
            Self::Page(page, width) => draw(bytes, page, width),
            #[cfg(test)]
            Self::Sleep => {
                std::thread::sleep(Duration::from_secs(60));
                Ok(Vec::new())
            }
            #[cfg(test)]
            Self::Hog => Ok(vec![1; 3 << 30]),
        }
    }
}

/// To call first thing in `main`, before any thread: when the program was started to draw a
/// PDF, does it and gives the code to end with.
pub fn worker() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != WORKER {
        return None;
    }
    let words: Vec<String> = args.filter_map(|word| word.into_string().ok()).collect();
    Some(answer(Job::of(&words)))
}

/// Reads the PDF from the input, and writes the answer: a byte that says how it went, then
/// what was asked for or the reason.
fn answer(job: Option<Job>) -> ExitCode {
    let limited = rustycrew_platform::memory::limit(MEMORY);
    // macOS refuses: its parent watches instead.
    if limited.is_err() && !cfg!(target_os = "macos") {
        return ExitCode::FAILURE;
    }
    let mut bytes = Vec::new();
    let Some(job) = job else {
        return ExitCode::FAILURE;
    };
    if std::io::stdin()
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let (status, payload) = match job.work(bytes) {
        Ok(done) => (0, done),
        Err(error) => {
            let status = if error.code == ErrorCode::NotFound {
                2
            } else {
                1
            };
            (status, error.message.into_bytes())
        }
    };
    let mut out = std::io::stdout().lock();
    let written = out
        .write_all(ANSWER)
        .and_then(|()| out.write_all(&[status]))
        .and_then(|()| out.write_all(&payload))
        .and_then(|()| out.flush());
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn command(job: Job) -> std::io::Result<Command> {
    // On Linux the very program that runs, even after an update replaced its file.
    let program = if cfg!(target_os = "linux") {
        PathBuf::from("/proc/self/exe")
    } else {
        std::env::current_exe()?
    };
    let mut command = Command::new(program);
    #[cfg(not(test))]
    command.arg(WORKER).args(job.words());
    // The program of the tests is the test harness: one of its tests is the worker.
    #[cfg(test)]
    command
        .args([
            "pdf::tests::as_a_worker",
            "--exact",
            "--nocapture",
            "--quiet",
        ])
        .env("RUSTYCREW_PDF_JOB", job.words().join(" "));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok(command)
}

/// Ends when the process takes more than the worker may, where the system does not see to it.
async fn outgrown(pid: Option<u32>) {
    let Some(pid) = pid.filter(|_| cfg!(target_os = "macos")) else {
        return std::future::pending().await;
    };
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let shown = Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .output()
            .await;
        let kilobytes = shown.ok().and_then(|shown| {
            String::from_utf8_lossy(&shown.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        });
        if kilobytes.is_some_and(|kilobytes| kilobytes > (1 << 20)) {
            return;
        }
    }
}

/// Gives the bytes to a worker and takes its answer. `None` when it had to be ended or
/// ended without one; it is gone by the time this returns.
async fn ask(bytes: Vec<u8>, job: Job, patience: Duration) -> Result<Option<Vec<u8>>, RpcError> {
    let mut command = command(job).map_err(internal)?;
    let (mut child, _group) = group::spawn(&mut command, Console::Own).map_err(internal)?;
    let (Some(mut input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(internal("the PDF worker has no pipes"));
    };
    let pid = child.id();
    let talk = async {
        let send = async move {
            // A worker that ended early is told by its answer.
            let _ = input.write_all(&bytes).await;
            let _ = input.shutdown().await;
        };
        let mut answer = Vec::new();
        let (_, read) = tokio::join!(send, output.read_to_end(&mut answer));
        read.ok().map(|_| answer)
    };
    let answer = tokio::select! {
        answer = tokio::time::timeout(patience, talk) => answer.ok().flatten(),
        () = outgrown(pid) => None,
    };
    // Ended and waited for, so that its place is free only once it is.
    let _ = child.kill().await;
    Ok(answer)
}

/// What the worker answered: the payload, or its reason.
fn answered(output: &[u8]) -> Option<Result<Vec<u8>, RpcError>> {
    let at = output
        .windows(ANSWER.len())
        .position(|part| part == ANSWER)?;
    let (status, payload) = output[at + ANSWER.len()..].split_first()?;
    let reason = || String::from_utf8_lossy(payload).into_owned();
    Some(match status {
        0 => Ok(payload.to_vec()),
        2 => Err(RpcError::new(ErrorCode::NotFound, reason())),
        _ => Err(invalid(reason())),
    })
}

/// What was made of a PDF, and the size and date of the file it was made of.
pub struct Done {
    pub output: Vec<u8>,
    pub size: u64,
    pub modified: u64,
}

/// Does `job` on a PDF of the workspace in a process of its own, a few at a time, with a
/// ceiling for its memory and its time.
pub async fn run(root: PathBuf, path: String, job: Job) -> Result<Done, RpcError> {
    within(root, path, job, PATIENCE).await
}

async fn within(
    root: PathBuf,
    path: String,
    job: Job,
    patience: Duration,
) -> Result<Done, RpcError> {
    let _permit = tokio::time::timeout(PATIENCE, DRAWING.acquire())
        .await
        .map_err(|_| {
            RpcError::new(
                ErrorCode::External,
                "Other PDF files are being drawn. Try again.",
            )
        })?
        .map_err(internal)?;
    let named = root.join(&path);
    let (bytes, size, modified) = tokio::task::spawn_blocking(move || read(&root, &path))
        .await
        .map_err(internal)??;
    let file = (named, size, modified);
    let failed = |list: &VecDeque<_>| list.contains(&file);
    if failed(&FAILED.lock().unwrap_or_else(PoisonError::into_inner)) {
        return Err(invalid(TOO_MUCH));
    }
    let Some(answer) = ask(bytes, job, patience)
        .await?
        .as_deref()
        .and_then(answered)
    else {
        let mut list = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
        if list.len() >= REMEMBERED {
            list.pop_front();
        }
        list.push_back(file);
        return Err(invalid(TOO_MUCH));
    };
    Ok(Done {
        output: answer?,
        size,
        modified,
    })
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

    #[test]
    fn as_a_worker() {
        if let Ok(words) = std::env::var("RUSTYCREW_PDF_JOB") {
            let words: Vec<String> = words.split(' ').map(str::to_owned).collect();
            let failed = answer(Job::of(&words)) != ExitCode::SUCCESS;
            std::process::exit(i32::from(failed));
        }
    }

    fn folder(files: &[(&str, Vec<u8>)]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            std::fs::write(folder.path().join(name), bytes).unwrap();
        }
        let root = std::fs::canonicalize(folder.path()).unwrap();
        (folder, root)
    }

    #[tokio::test]
    async fn a_worker_counts_draws_and_says_why_not() {
        let (_folder, root) = folder(&[("a.pdf", sample(3)), ("cut.pdf", b"%PDF-".to_vec())]);
        let info = run(root.clone(), "a.pdf".into(), Job::Info).await.unwrap();
        assert_eq!(info.output, 3u32.to_be_bytes());
        let page = run(root.clone(), "a.pdf".into(), Job::Page(2, 300)).await;
        assert_eq!(size(&page.unwrap().output), (300, 150));
        let missing = run(root.clone(), "a.pdf".into(), Job::Page(9, 300)).await;
        assert_eq!(missing.err().unwrap().code, ErrorCode::NotFound);
        let damaged = run(root, "cut.pdf".into(), Job::Info).await;
        assert_eq!(damaged.err().unwrap().message, DAMAGED);
    }

    #[tokio::test]
    async fn a_slow_or_greedy_file_is_ended_remembered_and_frees_its_place() {
        let files = ["a", "b", "c", "d"].map(|name| (name, sample(1)));
        let (_folder, root) = folder(&files);
        let short = Duration::from_millis(500);
        // More slow files than places.
        let slow = |name: &str| within(root.clone(), name.into(), Job::Sleep, short);
        let (a, b, c) = tokio::join!(slow("a"), slow("b"), slow("c"));
        for failed in [a, b, c] {
            assert_eq!(failed.err().unwrap().message, TOO_MUCH);
        }
        // macOS only watches the memory from outside.
        if !cfg!(target_os = "macos") {
            let greedy = run(root.clone(), "d".into(), Job::Hog).await;
            assert_eq!(greedy.err().unwrap().message, TOO_MUCH);
        }
        let again = run(root.clone(), "a".into(), Job::Info).await;
        assert_eq!(again.err().unwrap().message, TOO_MUCH);
        // A file that changed is tried again.
        std::fs::write(root.join("a"), sample(2)).unwrap();
        let info = run(root, "a".into(), Job::Info).await.unwrap();
        assert_eq!(info.output, 2u32.to_be_bytes());
    }

    #[test]
    fn only_what_follows_the_mark_is_an_answer() {
        assert!(answered(b"").is_none());
        assert!(answered(ANSWER).is_none());
        let noisy = [b"running 1 test\n", ANSWER, &[0, 7]].concat();
        assert_eq!(answered(&noisy).unwrap().unwrap(), [7]);
        let refused = [ANSWER, &[1], b"no"].concat();
        assert_eq!(answered(&refused).unwrap().unwrap_err().message, "no");
    }
}
