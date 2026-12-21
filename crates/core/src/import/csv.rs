//! Reading the CSV files password managers and browsers export, as RFC 4180 describes them:
//! comma-separated, with fields that hold commas, quotes or line breaks in double quotes and a
//! quote in one doubled. Rows end with CRLF, LF or CR. Exports that bend the rules are read
//! leniently: a quote inside an unquoted field is kept as it is.
//!
//! Rows are read one at a time, for the caller to make a credential of each and let it go, so
//! a file takes little more memory than its text. A row that can't be read (longer than
//! [`MAX_ROW_BYTES`], with a different number of fields than the header) is a
//! [`Row::Unreadable`] for the caller to count. A quote that never closes takes the rest of the
//! file with it, and each of the lines it took counts as a row that can't be read.

use super::{ImportError, MAX_ROW_BYTES};

/// The most columns a header may have: far more than any export's.
pub(super) const MAX_COLUMNS: usize = 1000;

/// One row after the header.
pub(super) enum Row {
    Fields(Vec<String>),
    /// This many rows that can't be read: one, or the lines a quote that never closes took.
    Unreadable(u32),
}

/// A CSV file: its header, and its rows still to read.
pub(super) struct Table<'a> {
    /// The header's column names as the file has them, trimmed.
    pub(super) names: Vec<String>,
    pub(super) rows: Rows<'a>,
}

impl Table<'_> {
    /// The first column called any of `names`, ignoring case.
    pub(super) fn column(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|wanted| {
            self.names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(wanted))
        })
    }
}

/// Reads a CSV file's header, which is its first row.
pub(super) fn table(text: &str) -> Result<Table<'_>, ImportError> {
    let mut records = Records { text, at: 0 };
    let names = match records.next() {
        Some(Record::Fields(names)) => names
            .into_iter()
            .map(|name| name.trim().to_owned())
            .collect::<Vec<_>>(),
        Some(Record::TooLong) => {
            return Err(ImportError::WrongFormat(format!(
                "its header has more than {MAX_COLUMNS} columns"
            )));
        }
        Some(Record::Unterminated(_)) => {
            return Err(ImportError::WrongFormat("its header can't be read".into()));
        }
        None => return Err(ImportError::WrongFormat("the file is empty".into())),
    };
    Ok(Table {
        rows: Rows {
            records,
            width: names.len(),
        },
        names,
    })
}

/// The rows after the header, each with as many fields as the header has columns.
pub(super) struct Rows<'a> {
    records: Records<'a>,
    width: usize,
}

impl Iterator for Rows<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        Some(match self.records.next()? {
            Record::Fields(fields) if fields.len() == self.width => Row::Fields(fields),
            Record::Fields(_) | Record::TooLong => Row::Unreadable(1),
            Record::Unterminated(lines) => Row::Unreadable(lines),
        })
    }
}

enum Record {
    Fields(Vec<String>),
    /// Longer than [`MAX_ROW_BYTES`], or with more than [`MAX_COLUMNS`] fields.
    TooLong,
    /// A quote that never closed, which took this many lines that aren't blank.
    Unterminated(u32),
}

/// Each record of the file. Blank lines are no record.
struct Records<'a> {
    text: &'a str,
    at: usize,
}

impl Iterator for Records<'_> {
    type Item = Record;

    fn next(&mut self) -> Option<Record> {
        while self.at < self.text.len() {
            match record(self.text, &mut self.at) {
                Record::Fields(fields) if fields.len() == 1 && fields[0].is_empty() => {}
                record => return Some(record),
            }
        }
        None
    }
}

/// Reads the record starting at `at`, leaving `at` at the next one. What a record too long to
/// read holds is not kept.
fn record(text: &str, at: &mut usize) -> Record {
    let bytes = text.as_bytes();
    let start = *at;
    let mut fields = Vec::new();
    let mut readable = true;
    loop {
        let mut field = String::new();
        if bytes.get(*at) == Some(&b'"') {
            *at += 1;
            loop {
                let Some(offset) = text[*at..].find('"') else {
                    *at = bytes.len();
                    let lines = text[start..]
                        .lines()
                        .filter(|line| !line.trim().is_empty())
                        .count();
                    return Record::Unterminated(u32::try_from(lines).unwrap_or(u32::MAX));
                };
                let quote = *at + offset;
                let escaped = bytes.get(quote + 1) == Some(&b'"');
                if readable {
                    field.push_str(&text[*at..quote + usize::from(escaped)]);
                }
                *at = quote + 1 + usize::from(escaped);
                if !escaped {
                    break;
                }
            }
        }
        // The unquoted part, or what follows a closing quote, up to the field's end.
        let end = text[*at..]
            .find([',', '\n', '\r'])
            .map_or(bytes.len(), |offset| *at + offset);
        readable = readable && fields.len() < MAX_COLUMNS && end - start <= MAX_ROW_BYTES;
        if readable {
            field.push_str(&text[*at..end]);
            fields.push(field);
        } else {
            // Read on to the record's end, keeping nothing.
            fields = Vec::new();
        }
        *at = end;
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
    if readable {
        Record::Fields(fields)
    } else {
        Record::TooLong
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows after a header `h`: each one's fields, or how many rows it is that can't be
    /// read.
    fn read(rows: &str) -> Vec<Result<Vec<String>, u32>> {
        table(&format!("h\n{rows}"))
            .unwrap()
            .rows
            .records
            .map(|record| match record {
                Record::Fields(fields) => Ok(fields),
                Record::TooLong => Err(1),
                Record::Unterminated(lines) => Err(lines),
            })
            .collect()
    }

    fn row(fields: &[&str]) -> Result<Vec<String>, u32> {
        Ok(fields.iter().map(|field| (*field).to_owned()).collect())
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
    fn a_quote_never_closed_makes_each_line_after_it_unreadable() {
        assert_eq!(
            read("a,b\n\"c,d\ne,f\n\ng,h\n"),
            vec![row(&["a", "b"]), Err(3)]
        );
    }

    #[test]
    fn a_quote_inside_an_unquoted_field_is_kept() {
        assert_eq!(read("5\" screen,x\n"), vec![row(&["5\" screen", "x"])]);
    }

    #[test]
    fn a_row_with_another_number_of_fields_than_the_header_is_unreadable() {
        let readable: Vec<bool> = table("a,b\n1,2\n1,2,3\n1\n")
            .unwrap()
            .rows
            .map(|row| matches!(row, Row::Fields(_)))
            .collect();
        assert_eq!(readable, [true, false, false]);
    }

    #[test]
    fn a_row_longer_than_an_import_reads_is_unreadable() {
        let long = "x".repeat(MAX_ROW_BYTES + 1);
        let quoted = format!("\"{}\"", "\"".repeat(MAX_ROW_BYTES));
        assert_eq!(
            read(&format!("a\n{long}\nb\n{quoted}")),
            vec![row(&["a"]), Err(1), row(&["b"]), Err(1)]
        );
    }

    #[test]
    fn a_header_with_too_many_columns_is_refused_and_so_are_rows_with_them() {
        let wide = ",".repeat(MAX_COLUMNS);
        assert!(matches!(table(&wide), Err(ImportError::WrongFormat(_))));
        let narrow = ",".repeat(MAX_COLUMNS - 1);
        assert_eq!(table(&narrow).unwrap().names.len(), MAX_COLUMNS);
        assert_eq!(read(&wide), vec![Err(1)]);
    }
}
