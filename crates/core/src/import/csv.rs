//! Reading the CSV files password managers and browsers export, as RFC 4180 describes them:
//! comma-separated, with fields that hold commas, quotes or line breaks in double quotes and a
//! quote in one doubled. Rows end with CRLF, LF or CR. Exports that bend the rules are read
//! leniently: a quote inside an unquoted field is kept as it is.
//!
//! A row that can't be read (a quote never closed, a row longer than an import reads, or a
//! different number of fields than the header) is a [`Row::Unreadable`], for the caller to count.

use super::{ImportError, MAX_ROW_BYTES};

/// One row after the header.
pub(super) enum Row {
    Fields(Vec<String>),
    Unreadable,
}

/// A CSV file: its header, and its rows.
pub(super) struct Table {
    /// The header's column names as the file has them, trimmed.
    pub(super) names: Vec<String>,
    pub(super) rows: Vec<Row>,
}

impl Table {
    /// The first column called any of `names`, ignoring case.
    pub(super) fn column(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|wanted| {
            self.names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(wanted))
        })
    }
}

/// Reads a CSV file whose first row is its header.
pub(super) fn table(text: &str) -> Result<Table, ImportError> {
    let mut records = records(text);
    let names = match records.next() {
        Some(Some(names)) => names
            .into_iter()
            .map(|name| name.trim().to_owned())
            .collect::<Vec<_>>(),
        Some(None) => return Err(ImportError::WrongFormat("its header can't be read".into())),
        None => return Err(ImportError::WrongFormat("the file is empty".into())),
    };
    let header_width = names.len();
    let rows = records
        .map(|record| match record {
            Some(fields) if fields.len() == header_width => Row::Fields(fields),
            _ => Row::Unreadable,
        })
        .collect();
    Ok(Table { names, rows })
}

/// Each record of the file: its fields, or `None` when it can't be read. Blank lines are no
/// record.
fn records(text: &str) -> impl Iterator<Item = Option<Vec<String>>> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            if at >= bytes.len() {
                return None;
            }
            let start = at;
            let (fields, unterminated) = record(text, &mut at);
            if unterminated || at - start > MAX_ROW_BYTES {
                return Some(None);
            }
            if fields.len() == 1 && fields[0].is_empty() {
                continue;
            }
            return Some(Some(fields));
        }
    })
}

/// Reads the record starting at `at`, leaving `at` at the next one. Whether a quote was left
/// open, which takes the rest of the file into the record.
fn record(text: &str, at: &mut usize) -> (Vec<String>, bool) {
    let bytes = text.as_bytes();
    let mut fields = Vec::new();
    let mut unterminated = false;
    loop {
        let mut field = String::new();
        if bytes.get(*at) == Some(&b'"') {
            *at += 1;
            loop {
                match text[*at..].find('"') {
                    None => {
                        field.push_str(&text[*at..]);
                        *at = bytes.len();
                        unterminated = true;
                        break;
                    }
                    Some(offset) => {
                        let quote = *at + offset;
                        field.push_str(&text[*at..quote]);
                        if bytes.get(quote + 1) == Some(&b'"') {
                            field.push('"');
                            *at = quote + 2;
                        } else {
                            *at = quote + 1;
                            break;
                        }
                    }
                }
            }
        }
        // The unquoted part, or what follows a closing quote, up to the field's end.
        let end = text[*at..]
            .find([',', '\n', '\r'])
            .map_or(bytes.len(), |offset| *at + offset);
        field.push_str(&text[*at..end]);
        *at = end;
        fields.push(field);
        match bytes.get(*at) {
            Some(b',') => *at += 1,
            Some(b'\r') => {
                *at += 1;
                if bytes.get(*at) == Some(&b'\n') {
                    *at += 1;
                }
                break;
            }
            Some(b'\n') => {
                *at += 1;
                break;
            }
            _ => break,
        }
    }
    (fields, unterminated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<Option<Vec<String>>> {
        records(text).collect()
    }

    fn row(fields: &[&str]) -> Option<Vec<String>> {
        Some(fields.iter().map(|field| (*field).to_owned()).collect())
    }

    #[test]
    fn quoted_fields_keep_commas_quotes_and_line_breaks() {
        assert_eq!(
            read("a,\"b, \"\"c\"\"\nd\",e\r\nf,,\n"),
            vec![row(&["a", "b, \"c\"\nd", "e"]), row(&["f", "", ""])]
        );
    }

    #[test]
    fn blank_lines_are_no_row_and_the_last_row_needs_no_line_break() {
        assert_eq!(
            read("a,b\n\n\r\nc,d"),
            vec![row(&["a", "b"]), row(&["c", "d"])]
        );
    }

    #[test]
    fn a_quote_never_closed_makes_the_rest_one_unreadable_row() {
        assert_eq!(read("a,b\n\"c,d\ne,f\n"), vec![row(&["a", "b"]), None]);
    }

    #[test]
    fn a_quote_inside_an_unquoted_field_is_kept() {
        assert_eq!(read("5\" screen,x\n"), vec![row(&["5\" screen", "x"])]);
    }

    #[test]
    fn a_row_with_another_number_of_fields_than_the_header_is_unreadable() {
        let table = table("a,b\n1,2\n1,2,3\n1\n").unwrap();
        let readable: Vec<bool> = table
            .rows
            .iter()
            .map(|row| matches!(row, Row::Fields(_)))
            .collect();
        assert_eq!(readable, [true, false, false]);
    }

    #[test]
    fn a_row_longer_than_an_import_reads_is_unreadable() {
        let long = "x".repeat(MAX_ROW_BYTES + 1);
        assert_eq!(
            read(&format!("a\n{long}\nb\n")),
            vec![row(&["a"]), None, row(&["b"])]
        );
    }
}
