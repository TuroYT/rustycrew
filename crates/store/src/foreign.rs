//! Reads a table from the database of another program without leaving a trace: nothing is
//! written, created or migrated, also while that program runs.
//!
//! SQLite normally makes a `-shm` file next to a database in WAL mode, even to read it. So:
//! - without a filled `-wal` the file is opened as immutable, which needs no other file;
//! - with one and its `-shm`, both are only read (`readonly_shm`);
//! - with a `-wal` alone, left by a crash or a copy, a private copy is read instead.

use rusqlite::{Connection, OpenFlags, types::ValueRef};
use rustycrew_platform::private;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// Most rows read from one table.
const MAX_ROWS: usize = 5_000;
/// A longer value is left out.
const MAX_VALUE_BYTES: usize = 1024 * 1024;
/// Largest database worth a copy.
const MAX_COPY_BYTES: u64 = 512 * 1024 * 1024;

/// The columns of a row that have a value, as text.
pub type Row = BTreeMap<String, String>;

#[derive(Debug, thiserror::Error)]
pub enum ForeignError {
    #[error("cannot read the database: {0}")]
    Io(#[from] io::Error),
    #[error("cannot read the database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the database has no table called {0}")]
    NoTable(String),
    #[error(
        "the database was not closed properly and is too large to copy. Start that program once and close it"
    )]
    TooLarge,
    #[error("the database keeps changing. Try again")]
    Changing,
}

/// The rows of `table`. Columns that this version of the table does not have are missing from
/// every row.
pub fn rows(database: &Path, table: &str, columns: &[&str]) -> Result<Vec<Row>, ForeignError> {
    // A program that starts or stops meanwhile makes or removes its files under our feet.
    for _ in 0..3 {
        match attempt(database, table, columns) {
            Err(ForeignError::Changing) => {}
            answer => return answer,
        }
    }
    Err(ForeignError::Changing)
}

fn attempt(database: &Path, table: &str, columns: &[&str]) -> Result<Vec<Row>, ForeignError> {
    let before = Look::at(database)?;
    if before.wal == 0 {
        let read = read(&open(database, "immutable=1")?, table, columns);
        // Nobody holds a writer back from an immutable file: what was read counts only if it
        // did not change.
        return if Look::at(database)? == before {
            read
        } else {
            Err(ForeignError::Changing)
        };
    }
    if before.has_shm {
        return match open(database, "readonly_shm=1").and_then(|conn| read(&conn, table, columns)) {
            Err(_) if Look::at(database)?.has_shm != before.has_shm => Err(ForeignError::Changing),
            answer => answer,
        };
    }
    let copy = Copy::of(database, before.size + before.wal)?;
    read(&open(&copy.database, "mode=ro")?, table, columns)
}

#[derive(PartialEq)]
struct Look {
    size: u64,
    modified: Option<SystemTime>,
    /// Bytes of the write-ahead log, 0 without one.
    wal: u64,
    has_shm: bool,
}

impl Look {
    fn at(database: &Path) -> io::Result<Self> {
        let file = fs::metadata(database)?;
        if !file.is_file() {
            return Err(io::Error::other("it is not a file"));
        }
        Ok(Self {
            size: file.len(),
            modified: file.modified().ok(),
            wal: fs::metadata(beside(database, "-wal")).map_or(0, |wal| wal.len()),
            has_shm: beside(database, "-shm").exists(),
        })
    }
}

fn beside(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// A private copy, gone with the value.
struct Copy {
    folder: PathBuf,
    database: PathBuf,
}

impl Copy {
    fn of(database: &Path, bytes: u64) -> Result<Self, ForeignError> {
        if bytes > MAX_COPY_BYTES {
            return Err(ForeignError::TooLarge);
        }
        let name = format!("rustycrew-import-{}", uuid::Uuid::new_v4());
        let folder = std::env::temp_dir().join(name);
        private::create_dir(&folder)?;
        let copy = Self {
            database: folder.join("copy.sqlite"),
            folder,
        };
        fs::copy(database, &copy.database)?;
        fs::copy(beside(database, "-wal"), beside(&copy.database, "-wal"))?;
        Ok(copy)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.folder) {
            tracing::warn!("cannot remove {}: {error}", self.folder.display());
        }
    }
}

fn open(database: &Path, how: &str) -> Result<Connection, ForeignError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let conn = Connection::open_with_flags(uri(database, how)?, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// `file:///C:/a%20b/c.sqlite?mode=ro`
fn uri(database: &Path, how: &str) -> io::Result<String> {
    let text = database
        .to_str()
        .ok_or_else(|| io::Error::other("its path is not valid UTF-8"))?;
    let text = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    let mut uri = String::from(if text.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:._-~".contains(&byte) {
            uri.push(byte.into());
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(format!("{uri}?{how}"))
}

fn read(conn: &Connection, table: &str, columns: &[&str]) -> Result<Vec<Row>, ForeignError> {
    let mut known = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let known = known
        .query_map([table], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    if known.is_empty() {
        return Err(ForeignError::NoTable(table.to_owned()));
    }
    let wanted: Vec<&str> = columns
        .iter()
        .copied()
        .filter(|column| known.iter().any(|name| name == column))
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    let list: Vec<String> = wanted.iter().map(|name| quoted(name)).collect();
    let sql = format!(
        "SELECT {} FROM {} LIMIT {MAX_ROWS}",
        list.join(", "),
        quoted(table)
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], |row| {
        let mut out = Row::new();
        for (at, name) in wanted.iter().enumerate() {
            if let Some(text) = text(row.get_ref(at)?) {
                out.insert((*name).to_owned(), text);
            }
        }
        Ok(out)
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn text(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Integer(number) => Some(number.to_string()),
        ValueRef::Real(number) => Some(number.to_string()),
        ValueRef::Text(bytes) if bytes.len() <= MAX_VALUE_BYTES => {
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
        ValueRef::Text(_) | ValueRef::Blob(_) | ValueRef::Null => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an address would read as something else. Windows has no `?` in names.
    const NAME: &str = if cfg!(windows) {
        "été #1 100%.sqlite"
    } else {
        "été #1 100%?.sqlite"
    };

    /// A database in WAL mode with one row in the file and one in the log.
    fn database(folder: &Path) -> (PathBuf, Connection) {
        let path = folder.join(NAME);
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch(
            "CREATE TABLE things (id TEXT, size INTEGER, data BLOB);
             INSERT INTO things VALUES ('é', 1, x'00');
             PRAGMA wal_checkpoint(TRUNCATE);
             INSERT INTO things VALUES ('two', NULL, NULL);",
        )
        .unwrap();
        (path, conn)
    }

    /// Everything of a folder: names, sizes and bytes.
    fn listing(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let entries = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap());
        let mut all: Vec<_> = entries
            .map(|entry| (entry.path(), fs::read(entry.path()).unwrap()))
            .collect();
        all.sort();
        all
    }

    fn ids(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row["id"].as_str()).collect()
    }

    const COLUMNS: &[&str] = &["id", "size", "data", "later"];

    const IN_USE: &str = "RUSTYCREW_TEST_DATABASE_IN_USE";

    /// The other program of the test below. In the same process SQLite would share what it
    /// knows of the file between both connections.
    #[test]
    #[ignore = "started by a_database_in_use_is_read_with_its_log_and_left_as_it_is"]
    fn another_program() {
        let Some(folder) = std::env::var_os(IN_USE) else {
            return;
        };
        let (_, writer) = database(Path::new(&folder));
        println!("READY");
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        writer
            .execute("INSERT INTO things VALUES ('three', 3, NULL)", [])
            .unwrap();
        println!("WRITTEN");
        io::stdin().read_line(&mut line).unwrap();
    }

    // Windows does not let another handle read the locked parts of `-shm`.
    #[cfg(unix)]
    #[test]
    fn a_database_in_use_is_read_with_its_log_and_left_as_it_is() {
        use std::{
            io::{BufRead, Write},
            process::{Command, Stdio},
        };
        let folder = tempfile::tempdir().unwrap();
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "foreign::tests::another_program"])
            .args(["--ignored", "--nocapture"])
            .env(IN_USE, folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut says = io::BufReader::new(other.stdout.take().unwrap()).lines();
        let mut wait_for = |word: &str| {
            let said = says.by_ref().any(|line| line.unwrap().contains(word));
            assert!(said, "the other program never said {word}");
        };
        let mut tell = other.stdin.take().unwrap();
        wait_for("READY");
        let path = folder.path().join(NAME);
        let before = listing(folder.path());
        assert_eq!(before.len(), 3, "the database, its log and its index");
        let read = rows(&path, "things", COLUMNS).unwrap();
        assert_eq!(ids(&read), ["é", "two"]);
        assert_eq!(read[0].get("size").map(String::as_str), Some("1"));
        assert!(!read[0].contains_key("data") && !read[0].contains_key("later"));
        assert!(!read[1].contains_key("size"));
        assert!(listing(folder.path()) == before, "the files changed");
        // The program goes on.
        writeln!(tell).unwrap();
        wait_for("WRITTEN");
        assert_eq!(rows(&path, "things", COLUMNS).unwrap().len(), 3);
        drop(tell);
        assert!(other.wait().unwrap().success());
    }

    #[test]
    fn what_a_crash_left_is_read_and_left_as_it_is() {
        let used = tempfile::tempdir().unwrap();
        let (path, _writer) = database(used.path());
        for files in [&["", "-wal"][..], &["", "-wal", "-shm"]] {
            let folder = tempfile::tempdir().unwrap();
            let left = folder.path().join("left.sqlite");
            for suffix in files {
                fs::copy(beside(&path, suffix), beside(&left, suffix)).unwrap();
            }
            let before = listing(folder.path());
            assert_eq!(ids(&rows(&left, "things", COLUMNS).unwrap()), ["é", "two"]);
            assert_eq!(listing(folder.path()), before, "{files:?}");
        }
    }

    #[test]
    fn a_closed_database_is_read_without_making_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let (path, conn) = database(folder.path());
        conn.close().unwrap();
        let before = listing(folder.path());
        assert_eq!(before.len(), 1);
        assert_eq!(rows(&path, "things", COLUMNS).unwrap().len(), 2);
        assert_eq!(listing(folder.path()), before);
    }

    #[test]
    fn what_is_not_there_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("none.sqlite");
        assert!(matches!(
            rows(&missing, "things", COLUMNS),
            Err(ForeignError::Io(_))
        ));
        assert!(!missing.exists());
        let garbage = folder.path().join("garbage.sqlite");
        fs::write(
            &garbage,
            "not a database at all, only some text\n".repeat(50),
        )
        .unwrap();
        assert!(matches!(
            rows(&garbage, "things", COLUMNS),
            Err(ForeignError::Sqlite(_))
        ));
        let (path, conn) = database(folder.path());
        conn.close().unwrap();
        assert!(matches!(
            rows(&path, "others", COLUMNS),
            Err(ForeignError::NoTable(_))
        ));
        assert!(rows(&path, "things", &["nothing"]).unwrap().is_empty());
        assert!(rows(folder.path(), "things", COLUMNS).is_err());
    }
}
