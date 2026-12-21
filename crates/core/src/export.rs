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
pub const BITWARDEN_CSV_HEADER: &str = "folder,favorite,type,name,notes,fields,reminder,login_uri,login_username,login_password,login_totp";

impl Vault {
    /// The Vault's Entries as a CSV in Bitwarden's layout ([`BITWARDEN_CSV_HEADER`]), one login
    /// per Entry, which Bitwarden and keefast's own import read back:
    ///
    /// - `folder` is the path of the Entry's Group below the root Group, as `Work/Servers`, and
    ///   empty for an Entry in the root Group.
    /// - `login_uri` is the Entry's URL and its other URLs, written as one CSV row inside the
    ///   field, as Bitwarden reads it.
    /// - `login_totp` is the TOTP settings as an `otpauth://` URI.
    /// - `fields` is the other custom fields, one `name: value` line each, protected or not.
    ///
    /// Records end in CRLF; a value holding a comma, a quote or a line break is quoted.
    pub fn bitwarden_csv(&self) -> Zeroizing<String> {
        let mut csv = Zeroizing::new(String::from(BITWARDEN_CSV_HEADER));
        csv.push_str("\r\n");
        for (folder, entry) in self.listed_entries() {
            let urls: Vec<&str> = std::iter::once(entry.url())
                .chain(entry.additional_urls().iter().map(String::as_str))
                .filter(|url| !url.is_empty())
                .collect();
            let login_uri = Zeroizing::new(csv_row(&urls));
            let totp = match entry.totp() {
                Some(Ok(totp)) => Some(totp.to_uri(entry.title(), entry.username())),
                _ => None,
            };
            let fields = Zeroizing::new(
                other_fields(entry)
                    .map(|(name, value)| format!("{name}: {value}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            let row = Zeroizing::new(csv_row(&[
                &folder,
                "",
                "login",
                entry.title(),
                entry.notes(),
                &fields,
                "",
                &login_uri,
                entry.username(),
                entry.password().expose_secret(),
                totp.as_ref().map_or("", |uri| uri.expose_secret()),
            ]));
            csv.push_str(&row);
            csv.push_str("\r\n");
        }
        csv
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
        let mut html = Zeroizing::new(String::new());
        html.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
        html.push_str(&format!("<title>{}</title>\n", escape_html(&title)));
        html.push_str(SHEET_STYLE);
        html.push_str("</head>\n<body>\n");
        html.push_str(&format!("<h1>{}</h1>\n", escape_html(&title)));
        html.push_str(&format!(
            "<p class=\"warn\">This sheet holds every password in the Vault unencrypted. Print \
             it, keep the paper somewhere safe, and delete this file. Written by keefast on {}.</p>\n",
            made.to_utc_string()
        ));
        let mut current: Option<String> = None;
        for (folder, entry) in self.listed_entries() {
            if current.as_deref() != Some(folder.as_str()) {
                if current.is_some() {
                    html.push_str("</tbody>\n</table>\n</section>\n");
                }
                let heading = if folder.is_empty() {
                    "(top Group)"
                } else {
                    &folder
                };
                html.push_str(&format!(
                    "<section>\n<h2>{}</h2>\n<table>\n<thead><tr><th>Title</th><th>Username</th>\
                     <th>Password</th><th>Website</th><th>TOTP secret</th><th>Notes</th></tr></thead>\n<tbody>\n",
                    escape_html(heading)
                ));
                current = Some(folder.clone());
            }
            let totp = match entry.totp() {
                Some(Ok(totp)) => Some(totp.secret()),
                _ => None,
            };
            let row = Zeroizing::new(format!(
                "<tr><td>{}</td><td class=\"mono\">{}</td><td class=\"mono\">{}</td><td>{}</td>\
                 <td class=\"mono\">{}</td><td class=\"notes\">{}</td></tr>\n",
                escape_html(entry.title()),
                escape_html(entry.username()),
                escape_html(entry.password().expose_secret()),
                escape_html(entry.url()),
                escape_html(totp.as_ref().map_or("", |secret| secret.expose_secret())),
                escape_html(entry.notes()),
            ));
            html.push_str(&row);
        }
        if current.is_some() {
            html.push_str("</tbody>\n</table>\n</section>\n");
        } else {
            html.push_str("<p>The Vault has no Entries.</p>\n");
        }
        html.push_str("</body>\n</html>\n");
        html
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

/// The values as one CSV record, without its line ending: a value holding a comma, a quote or a
/// line break is quoted, its quotes doubled.
fn csv_row(values: &[&str]) -> String {
    let mut row = String::new();
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            row.push(',');
        }
        if value.contains([',', '"', '\n', '\r']) {
            row.push('"');
            row.push_str(&value.replace('"', "\"\""));
            row.push('"');
        } else {
            row.push_str(value);
        }
    }
    row
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch => out.push(ch),
        }
    }
    out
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

    #[test]
    fn a_value_is_quoted_only_when_it_holds_a_comma_a_quote_or_a_line_break() {
        assert_eq!(csv_row(&["plain", "", "a b"]), "plain,,a b");
        assert_eq!(csv_row(&["a,b"]), "\"a,b\"");
        assert_eq!(csv_row(&["say \"hi\""]), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_row(&["one\ntwo", "cr\r"]), "\"one\ntwo\",\"cr\r\"");
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(
            escape_html("<b>&\"x'</b>"),
            "&lt;b&gt;&amp;&quot;x&#39;&lt;/b&gt;"
        );
    }
}
