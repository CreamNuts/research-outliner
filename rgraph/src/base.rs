//! The ground rules every module shares: one-line errors, what counts as whitespace and as a line
//! break, lengths in code points, file reads, paths, JSON text, SHA-1 and timestamps. Graphs,
//! session logs and the page are written and read under these rules, so they change only together.

use serde_json::Value;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// --- errors -----------------------------------------------------------------------

/// A failure reported in one line: `rgraph: <msg>` with exit 1, or, in a hook,
/// `rgraph hook <event>: <kind>: <msg>` with exit 0.
#[derive(Debug)]
pub struct Error {
    pub kind: &'static str,
    pub msg: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn cli(msg: impl Into<String>) -> Self {
        Error { kind: "CliError", msg: msg.into() }
    }
    pub fn graph(msg: impl Into<String>) -> Self {
        Error { kind: "GraphError", msg: msg.into() }
    }
    pub fn value(msg: impl Into<String>) -> Self {
        Error { kind: "ValueError", msg: msg.into() }
    }
    /// An I/O error on `path`: `[Errno 2] No such file or directory: 'x'`.
    pub fn os(e: &io::Error, path: &Path) -> Self {
        if e.kind() == io::ErrorKind::InvalidData {
            return Error::value(e.to_string());
        }
        let kind = match e.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => "PermissionError",
            _ => "OSError",
        };
        let msg = match e.raw_os_error() {
            Some(code) => format!("[Errno {code}] {}: '{}'", strerror(e), path.display()),
            None => format!("{e}: '{}'", path.display()),
        };
        Error { kind, msg }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

/// The C library's text for an I/O error, without Rust's `(os error N)`.
pub fn strerror(e: &io::Error) -> String {
    let s = e.to_string();
    match s.rfind(" (os error ") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

// --- text ---------------------------------------------------------------------------

/// Whitespace: Unicode White_Space plus the four ASCII separators U+001C..U+001F.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// Each run of whitespace as one space.
pub fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if is_space(c) {
            if !gap {
                out.push(' ');
            }
            gap = true;
        } else {
            out.push(c);
            gap = false;
        }
    }
    out
}

/// Lines, split at every Unicode line boundary (`\r\n` counts as one); no empty last line.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
            if c == '\r' && matches!(it.peek(), Some(&(_, '\n'))) {
                it.next();
                start += 1;
            }
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// JSONL physical lines: split ONLY on LF (`\n`), CRLF (`\r\n`), or bare CR (`\r`), never on
/// Unicode separators (U+0085, U+2028, U+2029) that are legal inside JSON string literals.
pub fn split_jsonl_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push(&s[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                out.push(&s[start..i]);
                i += 1;
                if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The first `n` code points.
pub fn take(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

pub fn len(s: &str) -> usize {
    s.chars().count()
}

// --- files ------------------------------------------------------------------------

fn universal_newlines(s: String) -> String {
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s
    }
}

/// A text file: strict UTF-8, `\r\n` and `\r` read as `\n`. A decoding failure is an
/// `InvalidData` error naming the byte and its position.
pub fn read_text(path: &Path) -> io::Result<String> {
    decode_text(fs::read(path)?)
}

/// [`read_text`] on bytes already read (so a caller can fingerprint exactly what it parsed).
pub fn decode_text(bytes: Vec<u8>) -> io::Result<String> {
    match String::from_utf8(bytes) {
        Ok(s) => Ok(universal_newlines(s)),
        Err(e) => {
            let at = e.utf8_error().valid_up_to();
            let b = e.as_bytes()[at];
            let why = match e.utf8_error().error_len() {
                None => "unexpected end of data",
                Some(_) if (0xc2..=0xf4).contains(&b) => "invalid continuation byte",
                Some(_) => "invalid start byte",
            };
            Err(io::Error::new(io::ErrorKind::InvalidData,
                format!("'utf-8' codec can't decode byte 0x{b:02x} in position {at}: {why}")))
        }
    }
}

/// A text file, with bytes that are not UTF-8 replaced.
pub fn read_lossy(path: &Path) -> io::Result<String> {
    Ok(universal_newlines(String::from_utf8_lossy(&fs::read(path)?).into_owned()))
}

/// The absolute path, symlinks resolved as far as the path exists, the rest kept.
pub fn realpath(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { cwd().join(p) };
    if let Ok(c) = fs::canonicalize(&abs) {
        return c;
    }
    let mut cur = PathBuf::from("/");
    for comp in abs.components() {
        match comp {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
            Component::ParentDir => {
                cur.pop();
            }
            Component::Normal(name) => {
                cur.push(name);
                if let Ok(c) = fs::canonicalize(&cur) {
                    cur = c;
                }
            }
        }
    }
    cur
}

/// Like `realpath`, but also follows dangling symlink components (such as `dir_a/.graph -> dir_b/.graph`
/// before `dir_b/.graph` has been created), capped at 40 hops to reject symlink loops.
pub fn resolve_path_following_dangling(p: &Path) -> Result<PathBuf> {
    let mut cur = realpath(p);
    for _ in 0..40 {
        let mut rebuilt = PathBuf::from("/");
        let mut followed = false;
        let comps: Vec<_> = cur.components().collect();
        for (i, comp) in comps.iter().enumerate() {
            match comp {
                Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
                Component::ParentDir => {
                    rebuilt.pop();
                }
                Component::Normal(name) => {
                    rebuilt.push(name);
                    if let Ok(m) = fs::symlink_metadata(&rebuilt) {
                        if m.file_type().is_symlink() {
                            let target = fs::read_link(&rebuilt).map_err(|e| Error::os(&e, &rebuilt))?;
                            let mut next = if target.is_absolute() {
                                target
                            } else {
                                rebuilt.parent().unwrap_or(Path::new("/")).join(target)
                            };
                            for rest in &comps[i + 1..] {
                                next.push(rest.as_os_str());
                            }
                            cur = realpath(&next);
                            followed = true;
                            break;
                        }
                    }
                }
            }
        }
        if !followed {
            return Ok(cur);
        }
    }
    Err(Error::cli(format!("심볼릭 링크가 순환합니다: {}", p.display())))
}

pub fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

/// This binary by its absolute path (exec may have named it relative to a folder `serve` leaves).
pub fn exe() -> PathBuf {
    std::env::current_exe().map(|p| fs::canonicalize(&p).unwrap_or(p)).unwrap_or_default()
}

pub fn home_dir() -> PathBuf {
    #[allow(deprecated)]
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// File modification time as Unix seconds.
pub fn mtime(m: &fs::Metadata) -> f64 {
    m.mtime() as f64 + m.mtime_nsec() as f64 / 1_000_000_000.0
}

/// Exclusive advisory file lock (`flock`), released when dropped.
pub struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: self.0 is an open file descriptor we own.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub fn lock(path: &Path) -> Result<Lock> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
    }
    let f = OpenOptions::new().create(true).read(true).write(true).open(path).map_err(|e| Error::os(&e, path))?;
    // SAFETY: f is an open file descriptor; LOCK_NB lets us bound contention, including hooks.
    let start = Instant::now();
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::WouldBlock || start.elapsed() >= Duration::from_secs(3) {
            return Err(Error::os(&e, path));
        }
        thread::sleep(Duration::from_millis(15));
    }
    Ok(Lock(f))
}

/// The executable `name` on PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| {
        fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    })
}

/// The extension of a file name (`a.tar.gz` → `.gz`; `.rc` has none).
pub fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A path written plainly: repeated slashes and `.` parts dropped, `..` kept.
pub fn pathstr(p: &str) -> String {
    let body = p.split('/').filter(|x| !x.is_empty() && *x != ".").collect::<Vec<_>>().join("/");
    match (p.starts_with('/'), body.is_empty()) {
        (true, _) => format!("/{body}"),
        (false, true) => ".".to_string(),
        (false, false) => body,
    }
}

/// A child's stdout and whether it succeeded, or None when it could not run or outlived `timeout`.
pub fn output(cmd: &mut Command, timeout: Duration) -> Option<(bool, Vec<u8>)> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let buf = reader.join().ok()?;
    status.map(|s| (s.success(), buf))
}

// --- shells -------------------------------------------------------------------

/// Whether a shell needs this word quoted.
pub fn needs_quotes(s: &str) -> bool {
    s.is_empty() || s.chars().any(|c| !(c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)))
}

// --- JSON text: `", "` and `": "` separators, non-ASCII as written ---------------------------

pub fn dumps(v: &Value, sort_keys: bool) -> String {
    let mut out = String::new();
    write_json(&mut out, v, sort_keys);
    out
}

fn write_json(out: &mut String, v: &Value, sort_keys: bool) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_str(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_json(out, x, sort_keys);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            if sort_keys {
                keys.sort();
            }
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_str(out, k);
                out.push_str(": ");
                write_json(out, &map[k], sort_keys);
            }
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0085}' => out.push_str("\\u0085"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// --- SHA-1 (the page's port and versions are derived from it) ---------------------------

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

pub fn sha1_hex(data: &[u8]) -> String {
    sha1(data).iter().map(|b| format!("{b:02x}")).collect()
}

// --- time -------------------------------------------------------------------------------

pub fn unix_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A Unix time in ISO 8601, UTC, with microseconds when given.
pub fn iso_utc(secs: i64, micros: Option<u32>) -> String {
    let (y, mo, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    let frac = micros.map(|u| format!(".{u:06}")).unwrap_or_default();
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}{frac}+00:00", s / 3600, s / 60 % 60, s % 60)
}

/// A session-log timestamp: UTC, microseconds, `+00:00`.
pub fn now_iso() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    iso_utc(d.as_secs() as i64, Some(d.subsec_micros()))
}

/// The local calendar date of a Unix time, YYYY-MM-DD.
pub fn local_date(secs: i64) -> String {
    // SAFETY: localtime_r only writes the `tm` we own.
    unsafe {
        #[allow(deprecated)] // time_t is 64-bit on both targets; the warning is about 32-bit musl
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return iso_utc(secs, None)[..10].to_string();
        }
        format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    }
}

pub fn today() -> String {
    local_date(unix_now().floor() as i64)
}

static ISO: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})(?:[T ]([0-9]{2})(?::([0-9]{2})(?::([0-9]{2})(?:\.([0-9]{1,6}))?)?)?)?(Z|[+-][0-9]{2}:[0-9]{2}(?::[0-9]{2})?)?$").unwrap()
});

/// An ISO 8601 time in the forms the logs and the page use, as a Unix time; a naive time is UTC.
pub fn parse_iso(s: &str) -> Option<f64> {
    let c = ISO.captures(s)?;
    let num = |i: usize| c.get(i).map_or(0, |m| m.as_str().parse::<i64>().unwrap_or(0));
    let (y, mo, d, h, mi, se) = (num(1), num(2), num(3), num(4), num(5), num(6));
    let days_in = [31, if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&mo) || d < 1 || d > days_in[(mo - 1) as usize] || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let frac = c.get(7).map_or(0.0, |m| format!("0.{}", m.as_str()).parse::<f64>().unwrap_or(0.0));
    let mut offset = 0i64;
    if let Some(tz) = c.get(8).map(|m| m.as_str()).filter(|t| *t != "Z") {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let parts: Vec<i64> = tz[1..].split(':').map(|p| p.parse().unwrap_or(0)).collect();
        offset = sign * (parts[0] * 3600 + parts[1] * 60 + parts.get(2).copied().unwrap_or(0));
    }
    let days = days_from_civil(y, mo as u32, d as u32);
    Some((days * 86_400 + h * 3600 + mi * 60 + se - offset) as f64 + frac)
}

/// Minutes since an ISO time; infinite when there is none or it does not parse.
pub fn minutes_since(iso: Option<&str>) -> f64 {
    match iso.and_then(parse_iso) {
        Some(t) => (unix_now() - t) / 60.0,
        None => f64::INFINITY,
    }
}

/// Whole days elapsed from `earlier` to `later` (ISO dates/timestamps), or `None` if unparseable.
pub fn days_between(earlier: &str, later: &str) -> Option<i64> {
    let a = parse_iso(earlier)?;
    let b = parse_iso(later)?;
    Some(((b - a) / 86_400.0).floor() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_vectors() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(iso_utc(0, None), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_utc(1_795_000_000, Some(42)), "2026-11-18T11:06:40.000042+00:00");
        assert_eq!(parse_iso("2026-11-18T11:06:40.000042+00:00"), Some(1_795_000_000.000042));
        assert_eq!(parse_iso("2026-11-18T20:06:40+09:00"), Some(1_795_000_000.0));
        assert_eq!(parse_iso("x"), None);
        assert_eq!(days_between("2026-11-10", "2026-11-10"), Some(0));
        assert_eq!(days_between("2026-11-10", "2026-11-11"), Some(1));
        assert_eq!(days_between("2026-11-10", "2026-11-17"), Some(7));
        assert_eq!(days_between("bad", "2026-11-17"), None);
    }

    #[test]
    fn lines_and_spaces() {
        assert_eq!(splitlines("a\r\nb\rc\u{2028}d\n"), vec!["a", "b", "c", "d"]);
        assert_eq!(split_jsonl_lines("a\u{2028}b\u{2029}c\u{0085}d\r\ne\n"), vec!["a\u{2028}b\u{2029}c\u{0085}d", "e"]);
        assert_eq!(dumps(&Value::String("x\u{2028}y\u{2029}z\u{0085}".into()), false), "\"x\\u2028y\\u2029z\\u0085\"");
        assert_eq!(collapse(" a \t\n b "), " a b ");
        assert_eq!(take("가나다", 2), "가나");
    }
}
