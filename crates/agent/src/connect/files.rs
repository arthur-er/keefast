//! A tool's config file as Connect reads and writes it. Such a file holds a token once
//! Connect has written it, so it is handled with care:
//!
//! - **No link out of the home directory.** A path that leads, through a symbolic link at any
//!   step, outside the directory the tool's config belongs in (the home directory, or the one a
//!   variable such as `CODEX_HOME` names) is refused. A link that stays inside it, as a dotfiles
//!   repository in the home directory makes, is followed, and the file it leads to is written.
//! - **Atomic.** The new text is written to a file beside the real one, flushed, and renamed
//!   over it, so a tool reading meanwhile sees the old file or the new one, never half of one.
//!   Just before the rename the file is read again: if a tool changed it since Connect read it,
//!   nothing is written and Connect says so, rather than undoing the tool's change.
//! - **Only the user reads a token**, on unix: a new file is `0600`, and new directories are
//!   `0700`. A file that was there and that Connect puts a token in loses its group's and
//!   others' bits and keeps the user's, so `0644` becomes `0600` and a read-only `0444`
//!   becomes `0400`: it is still replaced, through the rename, as its directory is writable. A
//!   write that only takes a token out, as Disconnect's, keeps the file's mode.
//! - **Its line endings and BOM stay.** A file whose every line ends in CRLF, as an editor on
//!   Windows saves one, is edited as if it ended in LF and written back with CRLF; a byte order
//!   mark at its start is kept. Callers see [`ConfigFile::text`] without either.
//! - **A backup first.** Before a file is changed, what it held is copied to keefast's own
//!   data directory, `keefast/connect-backups/<tool>/<file name>.<UTC time>`, `0600`, where no
//!   tool looks for config; the newest [`KEPT_BACKUPS`] of each file are kept.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::ConnectError;

/// How many backups of each file are kept, the newest.
pub const KEPT_BACKUPS: usize = 5;

/// A config file as read: where it is named, where it really is, and what it held.
#[derive(Debug)]
pub(super) struct ConfigFile {
    /// The path the tool reads.
    pub named: PathBuf,
    /// Where that path leads, through any links inside the boundary, in the operating system's
    /// resolved form: on Windows one starting with `\\?\`.
    pub real: PathBuf,
    /// Whether the file, or a directory on the way to it below the boundary, is a symbolic link
    /// (or a junction, on Windows). `real` differs from `named` without one too, as when the home
    /// directory is reached through a link, or on Windows, so this is what says the tool's file is
    /// elsewhere.
    pub linked: bool,
    /// Its text, without a byte order mark, with LF line endings if they were all CRLF; `None`
    /// when there is no such file yet.
    pub text: Option<String>,
    /// Its text as it is on disk.
    raw: Option<String>,
    style: Style,
}

/// How a file's text is laid out beyond what it says, kept when it is rewritten.
#[derive(Debug, Clone, Copy, Default)]
struct Style {
    /// It starts with a byte order mark.
    bom: bool,
    /// Every line ends in CRLF.
    crlf: bool,
}

impl Style {
    /// `raw`'s style, and its text without it.
    fn of(raw: &str) -> (Self, String) {
        let (bom, body) = match raw.strip_prefix('\u{feff}') {
            Some(body) => (true, body),
            None => (false, raw),
        };
        let lines = body.matches('\n').count();
        let crlf = lines > 0 && body.matches("\r\n").count() == lines;
        let body = if crlf {
            body.replace("\r\n", "\n")
        } else {
            body.to_owned()
        };
        (Self { bom, crlf }, body)
    }

    /// `text` in this style.
    fn apply(self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + text.len() / 16 + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        if self.crlf {
            out.push_str(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            out.push_str(text);
        }
        out
    }
}

/// Reads the config file at `path`, which must lead to somewhere inside `boundary`.
pub(super) fn open(path: &Path, boundary: &Path) -> Result<ConfigFile, ConnectError> {
    let real = resolve(path, boundary)?;
    let linked = through_link(path, boundary);
    let raw = match fs::read(&real) {
        Ok(bytes) => Some(
            String::from_utf8(bytes).map_err(|_| ConnectError::Unparseable {
                path: path.to_owned(),
                reason: "it isn't UTF-8 text".to_owned(),
            })?,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(path, error)),
    };
    let (style, text) = match &raw {
        Some(raw) => {
            let (style, text) = Style::of(raw);
            (style, Some(text))
        }
        None => (Style::default(), None),
    };
    Ok(ConfigFile {
        named: path.to_owned(),
        real,
        linked,
        text,
        raw,
        style,
    })
}

/// Where `path` leads once every symbolic link in it is followed, refused unless that is inside
/// `boundary`. The part of the path that doesn't exist yet is taken as written.
fn resolve(path: &Path, boundary: &Path) -> Result<PathBuf, ConnectError> {
    let outside = || ConnectError::OutsideHome {
        path: path.to_owned(),
    };
    if path
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Err(outside());
    }
    let boundary = fs::canonicalize(boundary).map_err(|error| io_error(boundary, error))?;
    // The nearest part of the path that is there, link or not, and what follows it.
    let mut there = path.to_path_buf();
    let mut rest = Vec::new();
    while fs::symlink_metadata(&there).is_err() {
        match (there.file_name(), there.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_owned());
                there = parent.to_path_buf();
            }
            _ => return Err(outside()),
        }
    }
    // A link that leads nowhere can't be followed, and isn't overwritten either.
    let mut real = fs::canonicalize(&there).map_err(|error| io_error(&there, error))?;
    for name in rest.iter().rev() {
        real.push(name);
    }
    if real.starts_with(&boundary) {
        Ok(real)
    } else {
        Err(outside())
    }
}

/// Whether `path`, or a directory on the way to it below `boundary`, is a link. `path` is under
/// `boundary` as written; were it not, every directory on the way is looked at.
fn through_link(path: &Path, boundary: &Path) -> bool {
    path.ancestors()
        .take_while(|step| *step != boundary)
        .any(|step| {
            fs::symlink_metadata(step).is_ok_and(|metadata| metadata.file_type().is_symlink())
        })
}

/// `path` as a person reads and types it: on Windows, without the `\\?\` that
/// [`fs::canonicalize`] puts before it. Elsewhere `path` itself.
pub(super) fn readable(path: &Path) -> PathBuf {
    if cfg!(windows)
        && let Some(plain) = path.to_str().and_then(without_verbatim_prefix)
    {
        return PathBuf::from(plain);
    }
    path.to_owned()
}

/// A Windows path without its verbatim prefix: `\\?\C:\…` as `C:\…`, and `\\?\UNC\server\…` as
/// `\\server\…`. `None` for any other path, kept as it is.
fn without_verbatim_prefix(path: &str) -> Option<String> {
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{share}"));
    }
    let rest = path.strip_prefix(r"\\?\")?;
    let drive = rest.as_bytes();
    (drive.len() >= 2 && drive[0].is_ascii_alphabetic() && drive[1] == b':')
        .then(|| rest.to_owned())
}

/// Where backups of one tool's files go.
#[derive(Debug, Clone)]
pub(super) struct Backups {
    pub dir: PathBuf,
}

impl Backups {
    /// Copies `file`'s text, as read, to a new backup, and drops the oldest beyond
    /// [`KEPT_BACKUPS`]. Returns the backup's path.
    fn keep(&self, file: &ConfigFile, text: &str) -> Result<PathBuf, ConnectError> {
        create_private_dirs(&self.dir)?;
        let name = file
            .named
            .file_name()
            .expect("a config file has a name")
            .to_string_lossy()
            .into_owned();
        let stamp = utc_stamp(SystemTime::now());
        // Backups made within one second are numbered after the latest, which the oldest of
        // them being pruned doesn't change.
        let latest = self
            .backups_of(&name)
            .iter()
            .map(|backup| stamp_order(backup))
            .filter(|(time, _)| *time == stamp)
            .map(|(_, n)| n)
            .max();
        let backup = match latest {
            None => self.dir.join(format!("{name}.{stamp}")),
            Some(n) => self.dir.join(format!("{name}.{stamp}-{}", n + 1)),
        };
        let mut out = private_file(&backup).map_err(|error| io_error(&backup, error))?;
        out.write_all(text.as_bytes())
            .and_then(|()| out.sync_all())
            .map_err(|error| io_error(&backup, error))?;
        self.prune(&name);
        Ok(backup)
    }

    /// Removes all but the newest [`KEPT_BACKUPS`] backups of the file called `name`. A backup
    /// that can't be removed is left: the change it guards matters more.
    fn prune(&self, name: &str) {
        let backups = self.backups_of(name);
        let extra = backups.len().saturating_sub(KEPT_BACKUPS);
        for old in &backups[..extra] {
            let _ = fs::remove_file(old);
        }
    }

    /// The backups of the file called `name`, oldest first.
    fn backups_of(&self, name: &str) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let prefix = format!("{name}.");
        let mut backups: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_str().is_some_and(|file| {
                    file.strip_prefix(&prefix).is_some_and(|stamp| {
                        !stamp.contains('.') && stamp.starts_with(|c: char| c.is_ascii_digit())
                    })
                })
            })
            .map(|entry| entry.path())
            .collect();
        backups.sort_by_key(|backup| stamp_order(backup));
        backups
    }
}

/// A backup's place in time: its stamp, then the number added to tell apart two made within
/// one second.
fn stamp_order(path: &Path) -> (String, u32) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stamp = name.rsplit('.').next().unwrap_or_default();
    match stamp.split_once('-') {
        Some((time, n)) => (time.to_owned(), n.parse().unwrap_or(0)),
        None => (stamp.to_owned(), 1),
    }
}

/// Writes `text` to `file`, in the file's own line endings and with its byte order mark, after
/// backing up what it held. A new file is readable by the user only, on unix; one that was there
/// keeps its mode, less its group's and others' bits when `private`, as when `text` holds a
/// token. Returns the backup, if the file was there.
pub(super) fn write(
    file: &ConfigFile,
    text: &str,
    backups: &Backups,
    private: bool,
) -> Result<Option<PathBuf>, ConnectError> {
    let text = file.style.apply(text);
    let dir = file
        .real
        .parent()
        .expect("a config file is in a directory")
        .to_path_buf();
    create_private_dirs(&dir)?;
    let backup = match &file.raw {
        Some(old) => Some(backups.keep(file, old)?),
        None => None,
    };
    let mode = mode_for(&file.real, private);
    let mut staged_name = file.real.file_name().unwrap_or_default().to_os_string();
    staged_name.push(format!(".keefast-{}.tmp", random_suffix()));
    let staged = dir.join(staged_name);
    let written = (|| {
        let mut out = private_file(&staged)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        drop(out);
        set_mode(&staged, mode)?;
        Ok::<_, io::Error>(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&staged);
        return Err(io_error(&file.named, error));
    }
    // A tool may have rewritten its file since it was read: its change wins, and Connect tries
    // nothing over it.
    let now = match fs::read(&file.real) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            return Err(io_error(&file.named, error));
        }
    };
    if now.as_deref() != file.raw.as_deref().map(str::as_bytes) {
        let _ = fs::remove_file(&staged);
        return Err(ConnectError::ChangedMeanwhile {
            path: file.named.clone(),
        });
    }
    if let Err(error) = fs::rename(&staged, &file.real) {
        let _ = fs::remove_file(&staged);
        return Err(io_error(&file.named, error));
    }
    Ok(backup)
}

/// Whether `file` could be written: a file made and removed again in its directory, or in the
/// nearest one that exists when its directory is still to be made.
pub(super) fn writable(file: &ConfigFile) -> Result<(), ConnectError> {
    let dir = file.real.parent().expect("a config file is in a directory");
    let Some(existing) = dir.ancestors().find(|dir| dir.is_dir()) else {
        return Ok(());
    };
    let probe = existing.join(format!(".keefast-{}.tmp", random_suffix()));
    match private_file(&probe) {
        Ok(out) => {
            drop(out);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(io_error(&readable(existing), error)),
    }
}

fn io_error(path: &Path, source: io::Error) -> ConnectError {
    ConnectError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Creates `dir` and its missing parents, readable by the user only on unix.
fn create_private_dirs(dir: &Path) -> Result<(), ConnectError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|error| io_error(&readable(dir), error))
}

/// Creates the new file `path`, readable and writable by the user only on unix.
fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The mode the rewritten file gets: a new one `0600`; an existing one its own, with only the
/// user's bits when `private`.
#[cfg(unix)]
fn mode_for(path: &Path, private: bool) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(path) {
        Ok(metadata) => {
            let mode = metadata.permissions().mode() & 0o7777;
            if private { mode & 0o700 } else { mode }
        }
        Err(_) => 0o600,
    }
}

#[cfg(not(unix))]
fn mode_for(_: &Path, _: bool) -> u32 {
    0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

fn random_suffix() -> String {
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).expect("the OS random number generator is available");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `time` in UTC as `YYYYMMDDTHHMMSSZ`, which sorts as time does.
pub(super) fn utc_stamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let of_day = seconds % 86_400;
    // Howard Hinnant's days-to-civil, for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        of_day / 3_600,
        of_day / 60 % 60,
        of_day % 60
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_windows_path_is_shown_without_its_verbatim_prefix() {
        assert_eq!(
            without_verbatim_prefix(r"\\?\C:\Users\me\.cursor\mcp.json").as_deref(),
            Some(r"C:\Users\me\.cursor\mcp.json")
        );
        assert_eq!(
            without_verbatim_prefix(r"\\?\UNC\server\share\me\mcp.json").as_deref(),
            Some(r"\\server\share\me\mcp.json")
        );
        assert_eq!(without_verbatim_prefix(r"C:\Users\me\mcp.json"), None);
        assert_eq!(without_verbatim_prefix(r"\\?\Volume{1234}\mcp.json"), None);
        assert_eq!(without_verbatim_prefix("/home/me/.cursor/mcp.json"), None);
    }

    #[test]
    fn a_backup_is_stamped_with_the_utc_time_it_was_made() {
        let at = |seconds| utc_stamp(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(at(0), "19700101T000000Z");
        assert_eq!(at(1_781_610_096), "20260616T114136Z");
        assert_eq!(at(951_782_400), "20000229T000000Z");
    }
}
