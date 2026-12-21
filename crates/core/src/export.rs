//! Writing a Vault out unencrypted, for another password manager or for paper: a CSV in
//! Bitwarden's layout and a printable emergency sheet. Both hold every password in the clear,
//! so the app asks before writing either, and writes it itself to a file the user picks: no
//! password crosses to the web UI (ADR 0004, ADR 0008).
//!
//! Both list the Entries outside the Recycle Bin, as they are now, without history or
//! attachments.

use secrecy::ExposeSecret;
use zeroize::Zeroizing;

use crate::{Entry, Group, GroupId, Timestamp, Vault, is_totp_field, names_a_website};

/// The CSV's header, Bitwarden's columns for a Vault of its own (not an organization's).
pub const BITWARDEN_CSV_HEADER: &str = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp";

impl Vault {
    /// The Vault's Entries as a CSV in Bitwarden's layout ([`BITWARDEN_CSV_HEADER`]), one login
    /// per Entry, which Bitwarden and keefast's own import read back:
    ///
    /// - `folder` is the path of the Entry's Group below the root Group, as `Work/Servers`, and
    ///   empty for an Entry in the root Group.
    /// - `reprompt` is `0`: Bitwarden asks for no master password again to show it.
    /// - `login_uri` is the Entry's URL and its other URLs, written as one CSV row inside the
    ///   field, as Bitwarden reads it.
    /// - `login_totp` is the TOTP settings as an `otpauth://` URI.
    /// - `fields` is the other custom fields, one `name: value` line each, protected or not.
    ///   Bitwarden splits each line at its last `": "` and keefast's import at its first, so a
    ///   field whose name or value holds a line break or `": "` wouldn't read back: it goes at
    ///   the end of `notes` instead, after a blank line, as Bitwarden's own importers put such
    ///   values.
    ///
    /// Records end in CRLF; a value holding a comma, a quote or a line break is quoted.
    pub fn bitwarden_csv(&self) -> Zeroizing<String> {
        let mut csv = SecretText::new();
        csv.push_str(BITWARDEN_CSV_HEADER);
        csv.push_str("\r\n");
        for (folder, entry) in self.listed_entries() {
            let mut login_uri = SecretText::new();
            let urls = std::iter::once(entry.url())
                .chain(entry.additional_urls().iter().map(String::as_str))
                .filter(|url| !url.is_empty());
            for (index, url) in urls.enumerate() {
                if index > 0 {
                    login_uri.push(',');
                }
                push_csv_field(&mut login_uri, url);
            }
            let totp = match entry.totp() {
                Some(Ok(totp)) => Some(totp.to_uri(entry.title(), entry.username())),
                _ => None,
            };
            let mut fields = SecretText::new();
            let mut notes = SecretText::new();
            notes.push_str(entry.notes());
            let mut flattened = 0;
            for (name, value) in other_fields(entry) {
                let line = if fits_a_fields_line(name, value) {
                    if !fields.as_str().is_empty() {
                        fields.push('\n');
                    }
                    &mut fields
                } else {
                    match (flattened, entry.notes().is_empty()) {
                        (0, true) => {}
                        (0, false) => notes.push_str("\n\n"),
                        _ => notes.push('\n'),
                    }
                    flattened += 1;
                    &mut notes
                };
                line.push_str(name);
                line.push_str(": ");
                line.push_str(value);
            }
            let columns: [&str; 11] = [
                &folder,
                "",
                "login",
                entry.title(),
                notes.as_str(),
                fields.as_str(),
                "0",
                login_uri.as_str(),
                entry.username(),
                entry.password().expose_secret(),
                totp.as_ref().map_or("", |uri| uri.expose_secret()),
            ];
            for (index, column) in columns.into_iter().enumerate() {
                if index > 0 {
                    csv.push(',');
                }
                push_csv_field(&mut csv, column);
            }
            csv.push_str("\r\n");
        }
        csv.into_inner()
    }

    /// The Vault's Entries as a page to print and keep somewhere safe: a self-contained HTML
    /// document, with no script and nothing fetched, a table per Group of each Entry's title,
    /// username, password, website, TOTP secret and notes. `made` is when it was written, which
    /// the page says.
    pub fn emergency_sheet(&self, made: Timestamp) -> Zeroizing<String> {
        let name = self.name();
        let title = match name.trim() {
            "" => "Emergency sheet".to_owned(),
            name => format!("Emergency sheet: {name}"),
        };
        let mut html = SecretText::new();
        html.push_str(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>",
        );
        push_html(&mut html, &title);
        html.push_str("</title>\n");
        html.push_str(SHEET_STYLE);
        html.push_str("</head>\n<body>\n<h1>");
        push_html(&mut html, &title);
        html.push_str("</h1>\n");
        html.push_str(
            "<p class=\"warn\">This sheet holds every password in the Vault unencrypted. Print \
             it, keep the paper somewhere safe, and delete this file. Written by keefast on ",
        );
        html.push_str(&made.to_utc_string());
        html.push_str(".</p>\n");
        let mut current: Option<String> = None;
        for (folder, entry) in self.listed_entries() {
            if current.as_deref() != Some(folder.as_str()) {
                if current.is_some() {
                    html.push_str("</tbody>\n</table>\n</section>\n");
                }
                html.push_str("<section>\n<h2>");
                push_html(
                    &mut html,
                    if folder.is_empty() {
                        "(top Group)"
                    } else {
                        &folder
                    },
                );
                html.push_str(
                    "</h2>\n<table>\n<thead><tr><th>Title</th><th>Username</th><th>Password</th>\
                     <th>Website</th><th>TOTP secret</th><th>Notes</th></tr></thead>\n<tbody>\n",
                );
                current = Some(folder.clone());
            }
            let totp = match entry.totp() {
                Some(Ok(totp)) => Some(totp.secret()),
                _ => None,
            };
            let cells = [
                ("", entry.title()),
                (" class=\"mono\"", entry.username()),
                (" class=\"mono\"", entry.password().expose_secret()),
                ("", entry.url()),
                (
                    " class=\"mono\"",
                    totp.as_ref().map_or("", |secret| secret.expose_secret()),
                ),
                (" class=\"notes\"", entry.notes()),
            ];
            html.push_str("<tr>");
            for (class, text) in cells {
                html.push_str("<td");
                html.push_str(class);
                html.push('>');
                push_html(&mut html, text);
                html.push_str("</td>");
            }
            html.push_str("</tr>\n");
        }
        if current.is_some() {
            html.push_str("</tbody>\n</table>\n</section>\n");
        } else {
            html.push_str("<p>The Vault has no Entries.</p>\n");
        }
        html.push_str("</body>\n</html>\n");
        html.into_inner()
    }

    /// Every Entry outside the Recycle Bin, depth first in Vault file order, with the path of
    /// its Group below the root Group.
    fn listed_entries(&self) -> Vec<(String, &Entry)> {
        fn walk<'a>(
            group: &'a Group,
            path: &str,
            bin: Option<GroupId>,
            out: &mut Vec<(String, &'a Entry)>,
        ) {
            for entry in group.entries() {
                out.push((path.to_owned(), entry));
            }
            for child in group.groups() {
                if Some(child.id()) == bin {
                    continue;
                }
                let path = match path {
                    "" => child.name().to_owned(),
                    path => format!("{path}/{}", child.name()),
                };
                walk(child, &path, bin, out);
            }
        }
        let mut entries = Vec::new();
        walk(self.root(), "", self.recycle_bin(), &mut entries);
        entries
    }
}

/// The Entry's custom fields that aren't kept in a column of their own: not its other URLs, nor
/// its TOTP settings when they can be read and so go in `login_totp`.
fn other_fields(entry: &Entry) -> impl Iterator<Item = (&str, &str)> {
    let totp_read = matches!(entry.totp(), Some(Ok(_)));
    entry
        .custom_fields()
        .iter()
        .filter(move |field| {
            !names_a_website(&field.name) && !(totp_read && is_totp_field(&field.name))
        })
        .map(|field| (field.name.as_str(), field.value.expose_secret()))
}

/// Whether `name: value` reads back as it was from one line of `fields`: Bitwarden and keefast
/// split the column at line breaks, then each line at a `": "`, Bitwarden's last and keefast's
/// first.
fn fits_a_fields_line(name: &str, value: &str) -> bool {
    [name, value]
        .iter()
        .all(|text| !text.contains(['\n', '\r']) && !text.contains(": "))
}

/// Text that holds secrets: wiped when dropped, and as it grows, since the buffer it outgrows is
/// wiped before it is freed, which a `Zeroizing<String>` that reallocates doesn't do.
struct SecretText(Zeroizing<String>);

impl SecretText {
    fn new() -> Self {
        Self(Zeroizing::new(String::new()))
    }

    fn push_str(&mut self, text: &str) {
        let needed = self.0.len() + text.len();
        if needed > self.0.capacity() {
            let mut grown = Zeroizing::new(String::with_capacity(
                needed.max(256).max(self.0.capacity() * 2),
            ));
            grown.push_str(&self.0);
            // The old buffer is wiped as it is dropped here.
            self.0 = grown;
        }
        self.0.push_str(text);
    }

    fn push(&mut self, ch: char) {
        self.push_str(ch.encode_utf8(&mut [0; 4]));
    }

    fn as_str(&self) -> &str {
        &self.0
    }

    fn into_inner(self) -> Zeroizing<String> {
        self.0
    }
}

/// Adds `value` as one CSV field: quoted, its quotes doubled, when it holds a comma, a quote or
/// a line break.
fn push_csv_field(out: &mut SecretText, value: &str) {
    if !value.contains([',', '"', '\n', '\r']) {
        out.push_str(value);
        return;
    }
    out.push('"');
    for (index, part) in value.split('"').enumerate() {
        if index > 0 {
            out.push_str("\"\"");
        }
        out.push_str(part);
    }
    out.push('"');
}

/// Adds `text`, escaped for HTML.
fn push_html(out: &mut SecretText, text: &str) {
    let mut rest = text;
    while let Some(at) = rest.find(['&', '<', '>', '"', '\'']) {
        out.push_str(&rest[..at]);
        out.push_str(match rest.as_bytes()[at] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => "&#39;",
        });
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
}

/// Plain print styles: black on white, a row never split across pages.
const SHEET_STYLE: &str = "<style>
body { font: 11pt/1.4 system-ui, sans-serif; color: #000; background: #fff; margin: 2em; }
h1 { font-size: 18pt; margin: 0 0 .4em; }
h2 { font-size: 13pt; margin: 1.4em 0 .4em; }
.warn { border: 2px solid #000; padding: .6em .8em; font-weight: 600; }
table { border-collapse: collapse; width: 100%; }
th, td { border: 1px solid #666; padding: .3em .5em; text-align: left; vertical-align: top; overflow-wrap: anywhere; }
th { background: #eee; }
tr { break-inside: avoid; }
.mono { font-family: ui-monospace, monospace; }
.notes { white-space: pre-wrap; }
</style>
";

#[cfg(test)]
mod tests {
    use super::*;

    fn csv_row(values: &[&str]) -> String {
        let mut row = SecretText::new();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                row.push(',');
            }
            push_csv_field(&mut row, value);
        }
        row.as_str().to_owned()
    }

    #[test]
    fn a_value_is_quoted_only_when_it_holds_a_comma_a_quote_or_a_line_break() {
        assert_eq!(csv_row(&["plain", "", "a b"]), "plain,,a b");
        assert_eq!(csv_row(&["a,b"]), "\"a,b\"");
        assert_eq!(csv_row(&["say \"hi\""]), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_row(&["one\ntwo", "cr\r"]), "\"one\ntwo\",\"cr\r\"");
    }

    #[test]
    fn html_is_escaped() {
        let mut html = SecretText::new();
        push_html(&mut html, "<b>&\"x'</b> é");
        assert_eq!(html.as_str(), "&lt;b&gt;&amp;&quot;x&#39;&lt;/b&gt; é");
    }

    #[test]
    fn secret_text_keeps_everything_pushed_as_it_grows() {
        let mut text = SecretText::new();
        let mut expected = String::new();
        for n in 0..500 {
            let part = format!("{n}é,");
            text.push_str(&part);
            expected.push_str(&part);
        }
        assert_eq!(text.as_str(), expected);
    }
}
