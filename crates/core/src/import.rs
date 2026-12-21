//! Importing credentials that another password manager or a browser exported: browser CSV
//! (Chrome, Edge, Firefox, Safari), Bitwarden JSON and CSV, 1Password CSV and 1PUX, and KeePass
//! XML. Each format is read by its own module into the same [`ImportedEntry`]s, which
//! [`Vault::add_import`] then adds to a Group in one edit.
//!
//! The format is the one the user chose, never guessed. Rows or items that can't be read are
//! counted in [`Import::skipped`] rather than dropped silently. Every format is read within
//! limits ([`MAX_IMPORT_BYTES`], [`MAX_IMPORT_ENTRIES`], and each module's own), so a huge or
//! hostile file fails with an [`ImportError`] instead of exhausting memory or the stack. Like
//! the rest of this crate, nothing here does I/O: the caller reads the file (ADR 0004 keeps the
//! passwords it holds out of the UI).

mod bitwarden_csv;
mod bitwarden_json;
mod browser_csv;
mod csv;
mod json;
mod keepass_xml;
mod onepassword_csv;
mod onepux;

use std::collections::{HashMap, HashSet};
use std::fmt;

use secrecy::SecretString;
use zeroize::Zeroizing;

use crate::edit::{FOLDER_ICON, Kind, insert_entry, is_standard_field, new_group, new_uuid, push};
use crate::vault::ADDITIONAL_URL_PREFIX;
use crate::xml::Element;
use crate::{
    CustomField, EditError, EntryColor, EntryFields, EntryIcon, EntryId, GroupId, Timestamp, Totp,
    TotpAlgorithm, Vault, parse_tags,
};

/// The largest file an import reads, and the most a 1PUX archive's data may inflate to.
pub const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;
/// The most Entries one import adds.
pub const MAX_IMPORT_ENTRIES: usize = 100_000;
/// The longest row of a CSV file, or value of a field, an import reads. Longer ones are skipped.
const MAX_ROW_BYTES: usize = 1024 * 1024;
/// The most custom fields one import adds, across its Entries.
const MAX_IMPORT_FIELDS: usize = 1_000_000;
/// How deep an import nests Groups below the Group imported into.
const MAX_GROUP_DEPTH: usize = 64;

/// What made the file being imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportFormat {
    /// The passwords CSV Chrome, Edge, Firefox and Safari export.
    BrowserCsv,
    /// Bitwarden's unencrypted `.json` export.
    BitwardenJson,
    /// Bitwarden's `.csv` export: `folder,favorite,type,name,notes,fields,reprompt,login_uri,…`.
    BitwardenCsv,
    /// 1Password's CSV export.
    OnePasswordCsv,
    /// 1Password's `.1pux` export: a zip archive holding `export.data`.
    OnePux,
    /// KeePass 2's or KeePassXC's XML export.
    KeePassXml,
}

/// Why a file couldn't be imported at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("the file is larger than an import reads")]
    TooLarge,
    #[error("the file holds more Entries than one import adds")]
    TooManyEntries,
    #[error("the file nests its Groups deeper than an import reads")]
    TooDeep,
    #[error("the file isn't UTF-8 text")]
    NotText,
    #[error("the export is encrypted")]
    Encrypted,
    /// The file isn't an export in the chosen format; the reason says what didn't match.
    #[error("not an export in this format: {0}")]
    WrongFormat(String),
}

/// What an exported file holds, read and ready to add to a Vault.
#[derive(Default)]
pub struct Import {
    pub entries: Vec<ImportedEntry>,
    /// Rows or items that couldn't be read, and so won't be imported.
    pub skipped: u32,
}

impl Import {
    /// The Groups the Entries go in, below the Group imported into, each once, in the order
    /// the file first names them. The Group imported into itself isn't one.
    pub fn groups(&self) -> Vec<&[String]> {
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for entry in &self.entries {
            for depth in 1..=entry.group.len() {
                let path = &entry.group[..depth];
                if seen.insert(path) {
                    groups.push(path);
                }
            }
        }
        groups
    }
}

/// One credential read from an exported file.
pub struct ImportedEntry {
    /// The Groups it goes in below the Group imported into, outermost first, such as a
    /// Bitwarden folder `Work/Email`'s `["Work", "Email"]`. Empty for that Group itself.
    pub group: Vec<String>,
    /// Its fields, with TOTP settings in an `otp` field and more URLs in `KP2A_URL` fields, as
    /// KeePassXC keeps them.
    pub fields: EntryFields,
}

/// Only counts and titles, never a secret.
impl fmt::Debug for Import {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Import")
            .field("entries", &self.entries)
            .field("skipped", &self.skipped)
            .finish()
    }
}

impl fmt::Debug for ImportedEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedEntry")
            .field("group", &self.group)
            .field("title", &self.fields.title)
            .finish_non_exhaustive()
    }
}

/// Reads an exported file of the given format.
pub fn parse_import(bytes: &[u8], format: ImportFormat) -> Result<Import, ImportError> {
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let import = match format {
        ImportFormat::BrowserCsv => browser_csv::parse(text(bytes)?)?,
        ImportFormat::BitwardenJson => bitwarden_json::parse(text(bytes)?)?,
        ImportFormat::BitwardenCsv => bitwarden_csv::parse(text(bytes)?)?,
        ImportFormat::OnePasswordCsv => onepassword_csv::parse(text(bytes)?)?,
        ImportFormat::OnePux => onepux::parse(bytes)?,
        ImportFormat::KeePassXml => keepass_xml::parse(text(bytes)?)?,
    };
    if import.entries.len() > MAX_IMPORT_ENTRIES {
        return Err(ImportError::TooManyEntries);
    }
    Ok(import)
}

/// The file as text, without a byte order mark.
fn text(bytes: &[u8]) -> Result<&str, ImportError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImportError::NotText)?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// Collects one credential, whatever the format calls its parts, then makes an
/// [`ImportedEntry`] of it. Its secrets are wiped when it is dropped, but not the copies the
/// reader parsed them from (CSV cells, JSON and XML trees), which are dropped unwiped.
#[derive(Default)]
pub(crate) struct Draft {
    group: Vec<String>,
    title: String,
    username: String,
    password: Zeroizing<String>,
    urls: Vec<String>,
    notes: String,
    totp: Option<Zeroizing<String>>,
    fields: Vec<(String, Zeroizing<String>, bool)>,
    tags: Vec<String>,
    expires: Option<Timestamp>,
    color: Option<EntryColor>,
    icon: EntryIcon,
}

impl Draft {
    /// The Group path, from a folder's name such as `Work/Email`.
    fn folder(&mut self, folder: &str) {
        self.group = folder
            .split('/')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
    }

    fn title(&mut self, title: &str) {
        self.title = title.trim().to_owned();
    }

    fn username(&mut self, username: &str) {
        self.username = username.to_owned();
    }

    fn password(&mut self, password: &str) {
        self.password = Zeroizing::new(password.to_owned());
    }

    /// Another URL: the first is the Entry's URL, the rest go in `KP2A_URL` fields.
    fn url(&mut self, url: &str) {
        let url = url.trim();
        if !url.is_empty() && !self.urls.iter().any(|known| known == url) {
            self.urls.push(url.to_owned());
        }
    }

    /// Adds to the notes, on a line of its own.
    fn notes(&mut self, notes: &str) {
        if notes.trim().is_empty() {
            return;
        }
        if !self.notes.is_empty() {
            self.notes.push('\n');
        }
        self.notes.push_str(notes);
    }

    /// TOTP settings: an `otpauth://` URI or a Base32 secret.
    fn totp(&mut self, totp: &str) {
        if !totp.trim().is_empty() {
            self.totp = Some(Zeroizing::new(totp.trim().to_owned()));
        }
    }

    /// A custom field. One with no value is left out.
    fn field(&mut self, name: &str, value: &str, protected: bool) {
        if !value.is_empty() {
            self.fields.push((
                name.trim().to_owned(),
                Zeroizing::new(value.to_owned()),
                protected,
            ));
        }
    }

    fn tag(&mut self, tag: &str) {
        self.tags.extend(parse_tags(tag));
    }

    /// The Entry, or `None` when the credential holds nothing at all.
    fn finish(self) -> Option<ImportedEntry> {
        let Draft {
            group,
            mut title,
            username,
            password,
            urls,
            notes,
            totp,
            fields,
            tags,
            expires,
            color,
            icon,
        } = self;
        let mut urls = urls.into_iter();
        let url = urls.next().unwrap_or_default();
        if title.is_empty()
            && username.is_empty()
            && password.is_empty()
            && url.is_empty()
            && notes.trim().is_empty()
            && totp.is_none()
            && fields.is_empty()
        {
            return None;
        }
        if title.is_empty() {
            title = site_name(&url).unwrap_or_else(|| username.clone());
        }

        let mut custom = Fields::default();
        for (index, url) in urls.enumerate() {
            let name = match index {
                0 => ADDITIONAL_URL_PREFIX.to_owned(),
                n => format!("{ADDITIONAL_URL_PREFIX}_{n}"),
            };
            custom.add(&name, &url, false);
        }
        if let Some(totp) = totp {
            // Settings keefast can read are kept as KeePassXC keeps them; others as they came,
            // so nothing is lost.
            match Totp::from_setup(&totp, TotpAlgorithm::Sha1, "", "") {
                Ok(settings) => {
                    use secrecy::ExposeSecret;
                    let uri = settings.to_uri(&title, &username);
                    custom.add("otp", uri.expose_secret(), true);
                }
                Err(_) => custom.add("TOTP", &totp, true),
            }
        }
        for (name, value, protected) in &fields {
            custom.add(name, value, *protected);
        }

        Some(ImportedEntry {
            group,
            fields: EntryFields {
                title,
                username,
                password: SecretString::from(password.as_str()),
                url,
                notes,
                custom_fields: custom.fields,
                tags,
                color,
                icon,
                expires,
                attachments: Vec::new(),
            },
        })
    }
}

/// An Entry's custom fields, each with a name of its own that isn't a standard field's.
#[derive(Default)]
struct Fields {
    fields: Vec<CustomField>,
    names: HashSet<String>,
    /// For a name taken, the last count tried in making another of it unique, so a file that
    /// repeats one name many times takes no longer to read than one that doesn't.
    counts: HashMap<String, u32>,
}

impl Fields {
    fn add(&mut self, name: &str, value: &str, protected: bool) {
        let name = match name.trim() {
            "" => "Field",
            name => name,
        };
        let taken =
            |names: &HashSet<String>, name: &str| is_standard_field(name) || names.contains(name);
        let mut unique = name.to_owned();
        if taken(&self.names, &unique) {
            let count = self.counts.entry(name.to_owned()).or_insert(1);
            while taken(&self.names, &unique) {
                *count += 1;
                unique = format!("{name} ({count})");
            }
        }
        self.names.insert(unique.clone());
        self.fields.push(CustomField {
            name: unique,
            value: SecretString::from(value),
            protected,
        });
    }
}

/// A site's host name, as a title for a credential that has none (browsers export none).
fn site_name(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok();
    let host = parsed.as_ref().and_then(url::Url::host_str);
    match host {
        Some(host) => Some(host.strip_prefix("www.").unwrap_or(host).to_owned()),
        None if !url.is_empty() => Some(url.to_owned()),
        None => None,
    }
}

/// Collects what each format's reader finds.
#[derive(Default)]
pub(crate) struct Collected {
    import: Import,
    fields: usize,
}

impl Collected {
    /// A credential read: imported, unless it holds nothing.
    fn add(&mut self, draft: Draft) -> Result<(), ImportError> {
        if draft.group.len() > MAX_GROUP_DEPTH {
            return Err(ImportError::TooDeep);
        }
        if let Some(entry) = draft.finish() {
            if self.import.entries.len() >= MAX_IMPORT_ENTRIES {
                return Err(ImportError::TooManyEntries);
            }
            self.fields += entry.fields.custom_fields.len();
            if self.fields > MAX_IMPORT_FIELDS {
                return Err(ImportError::TooLarge);
            }
            self.import.entries.push(entry);
        }
        Ok(())
    }

    /// Rows or items that couldn't be read.
    fn skip(&mut self, count: u32) {
        self.import.skipped = self.import.skipped.saturating_add(count);
    }

    fn finish(self) -> Import {
        self.import
    }
}

/// What [`Vault::add_import`] added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The Entries, in the file's order.
    pub entries: Vec<EntryId>,
    /// The Groups it made in Groups the Vault had, or the one new Group it was asked to import
    /// into: deleting the Entries, then those of these that hold no Entry, undoes the import.
    /// Groups it found already, by name, aren't among them, nor those it made inside the Groups
    /// it made.
    pub groups: Vec<GroupId>,
}

/// A Group the import puts Entries in: one the Vault has, or one it makes.
struct Target {
    existing: Option<GroupId>,
    name: String,
    entries: Vec<Element>,
    children: Vec<Target>,
    /// Where each child is in `children`, by name.
    child_names: HashMap<String, usize>,
}

impl Target {
    fn new(name: &str) -> Self {
        Self {
            existing: None,
            name: name.to_owned(),
            entries: Vec::new(),
            children: Vec::new(),
            child_names: HashMap::new(),
        }
    }

    fn push(&mut self, child: Target) -> &mut Target {
        self.child_names
            .insert(child.name.clone(), self.children.len());
        self.children.push(child);
        self.children.last_mut().expect("just pushed")
    }
}

impl Vault {
    /// Adds what was imported to `group`, or, with `new_group`, to a new Group of that name
    /// made in it, as one edit. An Entry's Groups below that are found by name or made. Refused,
    /// changing nothing, when the Group is gone or in the Recycle Bin.
    pub fn add_import(
        &mut self,
        group: GroupId,
        new_group: Option<&str>,
        import: &Import,
        now: Timestamp,
    ) -> Result<Imported, EditError> {
        if self.is_group_in_recycle_bin(group)? {
            return Err(EditError::InRecycleBin);
        }
        for entry in &import.entries {
            entry.fields.check(self)?;
        }
        let mut root = Target::new("");
        root.existing = Some(group);
        let mut made_new = false;
        if let Some(name) = new_group {
            root.push(Target::new(name));
            made_new = true;
        }

        let mut ids = Vec::with_capacity(import.entries.len());
        for entry in &import.entries {
            let (id, element) = self.new_entry(&entry.fields, now);
            ids.push(id);
            let mut target = &mut root;
            let path = new_group
                .into_iter()
                .chain(entry.group.iter().map(String::as_str));
            for name in path {
                target = self.child_target(target, name);
            }
            target.entries.push(element);
        }

        let mut groups = Vec::new();
        self.place(root, now, &mut groups)?;
        if made_new {
            groups.truncate(1);
        }
        self.refresh();
        Ok(Imported {
            entries: ids,
            groups,
        })
    }

    /// The Group called `name` in `parent`, found in the Vault when `parent` is one of its
    /// Groups, or made.
    fn child_target<'a>(&self, parent: &'a mut Target, name: &str) -> &'a mut Target {
        if let Some(&index) = parent.child_names.get(name) {
            return &mut parent.children[index];
        }
        let mut child = Target::new(name);
        // Never the Recycle Bin, which a folder may share a name with.
        let bin = self.recycle_bin();
        child.existing = parent
            .existing
            .and_then(|id| self.group(id))
            .and_then(|group| {
                group
                    .groups()
                    .iter()
                    .find(|g| g.name() == name && Some(g.id()) != bin)
            })
            .map(|group| group.id());
        parent.push(child)
    }

    /// Puts a Group the Vault has its new Entries and Groups. `made` gets the Groups made in
    /// it and in the Groups below it that the Vault has.
    fn place(
        &mut self,
        target: Target,
        now: Timestamp,
        made: &mut Vec<GroupId>,
    ) -> Result<(), EditError> {
        let id = target
            .existing
            .expect("only Groups the Vault has are placed into");
        let mut existing = Vec::new();
        let mut new = Vec::new();
        for child in target.children {
            match child.existing {
                Some(_) => existing.push(child),
                None => {
                    let (child_id, element) = build_group(child, now);
                    made.push(child_id);
                    new.push(element);
                }
            }
        }
        let path = self.path_to(Kind::Group, id.0)?;
        let element = self.at_mut(&path);
        for entry in target.entries {
            insert_entry(element, entry);
        }
        for group in new {
            push(element, group);
        }
        // Their paths are looked up again, as the Entries added above may have moved them.
        for child in existing {
            self.place(child, now, made)?;
        }
        Ok(())
    }
}

/// A new Group's element, with everything that goes in it.
fn build_group(target: Target, now: Timestamp) -> (GroupId, Element) {
    let id = new_uuid();
    let mut group = new_group(id, &target.name, FOLDER_ICON, now);
    for entry in target.entries {
        insert_entry(&mut group, entry);
    }
    for child in target.children {
        push(&mut group, build_group(child, now).1);
    }
    (GroupId(id), group)
}

/// Group names by id, as Bitwarden and 1Password list them.
type Names = HashMap<String, String>;
