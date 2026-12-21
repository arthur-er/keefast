//! What reading a hostile export costs: files within the import's size limit that would take
//! gigabytes, or minutes, read naively are refused, having taken little more memory than their
//! own text. Allocations are counted by this test binary's global allocator, so it holds one
//! test only, and nothing else allocates while it runs.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use keefast_core::{ImportError, ImportFormat, MAX_IMPORT_BYTES, parse_import};

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let current = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(current, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1024 * 1024;

/// A file just within the size limit: `head`, then `unit` as many times as fit, then `tail`.
fn filled(head: &str, unit: &str, tail: &str) -> Vec<u8> {
    let room = MAX_IMPORT_BYTES as usize - head.len() - tail.len();
    let mut file = String::with_capacity(MAX_IMPORT_BYTES as usize);
    file.push_str(head);
    file.push_str(&unit.repeat(room / unit.len()));
    file.push_str(tail);
    file.into_bytes()
}

/// How the import of `file` ends, the most memory it took above what was held before, and how
/// long it took.
fn import(file: &[u8], format: ImportFormat) -> (Result<usize, ImportError>, usize, Duration) {
    let before = CURRENT.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let start = Instant::now();
    let result = parse_import(file, format).map(|import| import.entries.len());
    let took = start.elapsed();
    (result, PEAK.load(Ordering::Relaxed) - before, took)
}

#[test]
fn hostile_files_are_refused_before_they_are_built() {
    let wide_header = format!(
        "{}url,password\n",
        "x,".repeat(MAX_IMPORT_BYTES as usize / 4)
    );
    let many_columns: String = (0..999).map(|n| format!("c{n},")).collect();
    let cases: [(&str, Vec<u8>, ImportFormat, ImportError); 7] = [
        (
            "CSV rows",
            filled("url,password\n", "x,\n", ""),
            ImportFormat::BrowserCsv,
            ImportError::TooManyEntries,
        ),
        (
            "a CSV header of millions of columns",
            wide_header.into_bytes(),
            ImportFormat::BrowserCsv,
            ImportError::WrongFormat("its header has more than 1000 columns".into()),
        ),
        (
            "CSV rows of hundreds of fields",
            filled(
                &format!("{many_columns}title\n"),
                &format!("{}x\n", "x,".repeat(999)),
                "",
            ),
            ImportFormat::OnePasswordCsv,
            ImportError::TooLarge,
        ),
        (
            "a CSV folder of thousands of Groups",
            filled(
                "folder,type,name\n",
                &format!("{},login,x\n", "a/".repeat(100)),
                "",
            ),
            ImportFormat::BitwardenCsv,
            ImportError::TooDeep,
        ),
        (
            "JSON objects",
            filled("{\"items\":[", "{\"a\":1},", "{}]}"),
            ImportFormat::BitwardenJson,
            ImportError::TooLarge,
        ),
        (
            "JSON numbers",
            filled("{\"items\":[[", "1,", "1]]}"),
            ImportFormat::BitwardenJson,
            ImportError::TooLarge,
        ),
        (
            "XML elements",
            filled("<KeePassFile>", "<a/>", "</KeePassFile>"),
            ImportFormat::KeePassXml,
            ImportError::TooLarge,
        ),
    ];
    for (name, file, format, refused) in cases {
        assert!(file.len() as u64 <= MAX_IMPORT_BYTES, "{name}");
        let (result, peak, took) = import(&file, format);
        println!("{name}: {result:?}, {} MiB, {took:?}", peak / MIB);
        assert_eq!(result, Err(refused), "{name}");
        assert!(peak < 256 * MIB, "{name} took {} MiB", peak / MIB);
    }
}
