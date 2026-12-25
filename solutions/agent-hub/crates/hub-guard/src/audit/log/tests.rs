use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::SystemTime;

use hub_protocol::channel::DenyCode;
use hub_protocol::key::ClientId;

use super::*;

type Edit = fn(String) -> String;

fn event(action: AuditAction) -> AuditEvent {
    AuditEvent {
        client: Some(ClientId::parse(&"a".repeat(32)).expect("client")),
        client_name: Some("phone \"one\"\n".to_owned()),
        evidence: Some(vec![1, 2, 3]),
        ..AuditEvent::new(SystemTime::UNIX_EPOCH, action, Ok(()))
    }
}

fn fill(audit: &FileAudit, records: usize) {
    for _ in 0..records {
        audit
            .record(event(AuditAction::AUDIT_ACTION_OPEN_GRANT))
            .expect("recorded");
    }
}

fn only_segment(directory: &Path) -> PathBuf {
    segment_path(directory, 1)
}

fn rewrite(path: &Path, change: impl FnOnce(String) -> String) {
    let content = std::fs::read_to_string(path).expect("log");
    std::fs::write(path, change(content)).expect("changed log");
}

fn sequences(audit: &FileAudit, before: Option<u64>, size: usize) -> Vec<u64> {
    let page = audit.page(before, size).expect("page");
    page.into_iter().map(|(sequence, _)| sequence).collect()
}

#[test]
fn the_chain_continues_after_a_restart() {
    let directory = tempfile::tempdir().expect("directory");
    let audit = FileAudit::open(directory.path()).expect("log");
    fill(&audit, 3);
    let head = audit.head();
    drop(audit);
    let audit = FileAudit::open(directory.path()).expect("log");
    assert_eq!(audit.head(), head);
    fill(&audit, 1);
    let verified = verify_directory(directory.path()).expect("intact");
    assert_eq!(verified, Some(audit.head()));
    assert_eq!(audit.head().sequence, 4);
}

#[test]
fn an_edited_removed_or_reordered_line_is_found() {
    let edits: [(&str, Edit); 5] = [
        ("edit", |log| log.replacen("OPEN_GRANT", "OPEN_APPXX", 1)),
        ("remove", |log| {
            let lines: Vec<&str> = log.lines().collect();
            format!("{}\n{}\n", lines[0], lines[2])
        }),
        ("swap", |log| {
            let lines: Vec<&str> = log.lines().collect();
            format!("{}\n{}\n{}\n", lines[1], lines[0], lines[2])
        }),
        ("cut the start", |log| {
            let lines: Vec<&str> = log.lines().collect();
            format!("{}\n{}\n", lines[1], lines[2])
        }),
        ("insert", |log| format!("{{}}\n{log}")),
    ];
    for (name, edit) in edits {
        let directory = tempfile::tempdir().expect("directory");
        fill(&FileAudit::open(directory.path()).expect("log"), 3);
        rewrite(&only_segment(directory.path()), edit);
        assert!(verify_directory(directory.path()).is_err(), "{name}");
        assert!(FileAudit::open(directory.path()).is_err(), "{name}");
    }
}

#[test]
fn a_line_that_was_never_finished_is_dropped() {
    let directory = tempfile::tempdir().expect("directory");
    fill(&FileAudit::open(directory.path()).expect("log"), 2);
    rewrite(&only_segment(directory.path()), |log| {
        format!("{log}{{\"hash\":\"ab")
    });
    assert!(verify_directory(directory.path()).is_err());
    let audit = FileAudit::open(directory.path()).expect("log");
    fill(&audit, 1);
    assert_eq!(audit.head().sequence, 3);
    assert!(verify_directory(directory.path()).is_ok());
}

#[test]
fn a_change_under_a_running_guard_stops_the_log() {
    let directory = tempfile::tempdir().expect("directory");
    let audit = FileAudit::open(directory.path()).expect("log");
    fill(&audit, 2);
    rewrite(&only_segment(directory.path()), |log| {
        log.lines().next().expect("line").to_owned() + "\n"
    });
    let refused = audit.record(event(AuditAction::AUDIT_ACTION_LOCK));
    assert_eq!(refused, Err(AuditUnavailable));
    assert!(!audit.is_writable());
}

#[test]
fn old_segments_leave_and_the_rest_still_verifies() {
    let directory = tempfile::tempdir().expect("directory");
    let audit = FileAudit::open_with(directory.path(), 1).expect("log");
    fill(&audit, MAX_SEGMENTS + 5);
    let segments = list_segments(directory.path()).expect("segments");
    assert_eq!(segments.len(), MAX_SEGMENTS);
    assert_eq!(segments[0], 6);
    assert_eq!(
        verify_directory(directory.path()).expect("intact"),
        Some(audit.head())
    );
    assert_eq!(sequences(&audit, None, 3), [37, 36, 35]);
    assert_eq!(sequences(&audit, Some(8), 10), [7, 6]);
}

#[test]
fn pages_run_from_the_newest_record_to_the_first() {
    let directory = tempfile::tempdir().expect("directory");
    let audit = FileAudit::open_with(directory.path(), 1500).expect("log");
    assert!(sequences(&audit, None, 4).is_empty());
    fill(&audit, 10);
    assert!(list_segments(directory.path()).expect("segments").len() > 1);
    assert_eq!(sequences(&audit, None, 4), [10, 9, 8, 7]);
    assert_eq!(sequences(&audit, Some(7), 4), [6, 5, 4, 3]);
    assert_eq!(sequences(&audit, Some(3), 4), [2, 1]);
    assert!(sequences(&audit, Some(1), 4).is_empty());
    let (_, stored) = audit.page(None, 1).expect("page").remove(0);
    assert_eq!(stored.action(), AuditAction::AUDIT_ACTION_OPEN_GRANT);
    assert_eq!(stored.client_name.as_deref(), Some("phone \"one\"\n"));
}

struct SmallDisk {
    content: Vec<u8>,
    room: Arc<AtomicU64>,
    size: Arc<AtomicU64>,
}

impl Write for SmallDisk {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let room = self.room.load(Ordering::SeqCst);
        let size = self.size.load(Ordering::SeqCst);
        let fits = usize::try_from(room.saturating_sub(size)).expect("size");
        if fits == 0 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let written = bytes.len().min(fits);
        self.content.extend_from_slice(&bytes[..written]);
        self.size
            .fetch_add(u64::try_from(written).expect("size"), Ordering::SeqCst);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl LogFile for SmallDisk {
    fn size(&self) -> io::Result<u64> {
        Ok(self.size.load(Ordering::SeqCst))
    }

    fn cut(&self, length: u64) -> io::Result<()> {
        self.size.store(length, Ordering::SeqCst);
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_full_disk_refuses_the_record_and_leaves_no_half_line() {
    let (room, size) = (Arc::new(AtomicU64::new(700)), Arc::new(AtomicU64::new(0)));
    let disk = SmallDisk {
        content: Vec::new(),
        room: room.clone(),
        size: size.clone(),
    };
    let audit = FileAudit::with_file(Path::new("/nonexistent"), Box::new(disk));
    fill(&audit, 1);
    let (length, head) = (size.load(Ordering::SeqCst), audit.head());
    let refused = AuditEvent::new(
        SystemTime::UNIX_EPOCH,
        AuditAction::AUDIT_ACTION_LOCK,
        Err(DenyCode::DENY_CODE_INTERNAL),
    );
    room.store(length + 10, Ordering::SeqCst);
    assert_eq!(audit.record(refused.clone()), Err(AuditUnavailable));
    assert_eq!(size.load(Ordering::SeqCst), length);
    assert_eq!(audit.head(), head);
    assert!(!audit.is_writable());
    room.store(10_000, Ordering::SeqCst);
    assert_eq!(audit.record(refused), Ok(()));
    assert_eq!(audit.head().sequence, 2);
    assert!(audit.is_writable());
}
