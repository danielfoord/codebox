//! A run's output: read from a stage's streams and sent as `Output` events, within the run's budget.

use std::time::Duration;

use codebox_domain::run::limits::OUTPUT_BYTES as OUTPUT_LIMIT;
use codebox_domain::{OutputStream, RunEvent};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};

/// Output is sent once this much is buffered...
const FLUSH_BYTES: usize = 4096;
/// ...or this long after the first unsent byte, whichever comes first.
const FLUSH_AFTER: Duration = Duration::from_millis(50);

/// How much of each stream a run has used so far, across all its stages. Output past the budget is read and
/// dropped, so a stage never blocks on a full pipe.
#[derive(Debug, Default, Clone, Copy)]
pub struct Budget {
    pub used: usize,
    pub truncated: bool,
}

/// Forwards `reader` to `events` as `Output` events: batched, cut at UTF-8 character boundaries,
/// and capped by `budget`. Returns the updated budget once the reader is exhausted.
pub async fn pump(
    mut reader: impl AsyncRead + Unpin,
    stream: OutputStream,
    mut budget: Budget,
    events: mpsc::Sender<RunEvent>,
) -> Budget {
    let mut pending = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut eof = false;

    while !eof {
        // Wait for output, then gather more for a moment so chatty programs don't produce one event per write.
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => eof = true,
            Ok(read) => pending.extend_from_slice(&buffer[..read]),
        }
        let deadline = Instant::now() + FLUSH_AFTER;
        while !eof && pending.len() < FLUSH_BYTES {
            match timeout_at(deadline, reader.read(&mut buffer)).await {
                Ok(Ok(0) | Err(_)) => eof = true,
                Ok(Ok(read)) => pending.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }

        if budget.truncated {
            pending.clear();
            continue;
        }
        let room = OUTPUT_LIMIT - budget.used;
        let over = pending.len() > room;
        if over {
            pending.truncate(room);
            budget.truncated = true;
        }
        let (text, kept) = take_utf8(&mut pending, eof || over);
        budget.used += kept;
        if over {
            pending.clear();
        }
        if !text.is_empty() {
            let _ = events.send(RunEvent::Output { stream, data: text }).await;
        }
    }
    budget
}

/// Takes the longest prefix of `pending` that is complete UTF-8, leaving a partial trailing character for
/// the next chunk (unless `last`). Invalid bytes become U+FFFD. Returns the text and the bytes consumed.
fn take_utf8(pending: &mut Vec<u8>, last: bool) -> (String, usize) {
    let complete = match std::str::from_utf8(pending) {
        Err(error) if error.error_len().is_none() && !last => error.valid_up_to(),
        _ => pending.len(),
    };
    let rest = pending.split_off(complete);
    let text = String::from_utf8_lossy(pending).into_owned();
    *pending = rest;
    (text, complete)
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;

    async fn collect(input: &[u8]) -> (String, usize, Budget) {
        let (tx, mut rx) = mpsc::channel(1024);
        let budget = pump(input, OutputStream::Stdout, Budget::default(), tx).await;
        let mut text = String::new();
        let mut events = 0;
        while let Ok(RunEvent::Output { data, .. }) = rx.try_recv() {
            text.push_str(&data);
            events += 1;
        }
        (text, events, budget)
    }

    #[tokio::test]
    async fn forwards_everything_under_the_limit() {
        let (text, _, budget) = collect(b"hello\nworld\n").await;
        assert_eq!(text, "hello\nworld\n");
        assert!(!budget.truncated);
        assert_eq!(budget.used, 12);
    }

    #[tokio::test]
    async fn caps_output_exactly_at_the_limit() {
        let input = vec![b'x'; OUTPUT_LIMIT * 3];
        let (text, _, budget) = collect(&input).await;
        assert_eq!(text.len(), OUTPUT_LIMIT);
        assert!(budget.truncated);
    }

    #[tokio::test]
    async fn the_budget_carries_across_stages() {
        let (tx, _rx) = mpsc::channel(1024);
        let first = pump(
            &vec![b'a'; OUTPUT_LIMIT - 10][..],
            OutputStream::Stdout,
            Budget::default(),
            tx.clone(),
        )
        .await;
        let second = pump(&b"0123456789abcdef"[..], OutputStream::Stdout, first, tx).await;
        assert_eq!(second.used, OUTPUT_LIMIT);
        assert!(second.truncated);
    }

    #[test]
    fn never_splits_a_character() {
        let mut pending = "héllo".as_bytes()[..2].to_vec(); // "h" plus the first byte of "é"
        assert_eq!(take_utf8(&mut pending, false), ("h".into(), 1));
        assert_eq!(pending.len(), 1);
        pending.extend_from_slice(&"héllo".as_bytes()[2..]);
        assert_eq!(take_utf8(&mut pending, false), ("éllo".into(), 5));
        assert!(pending.is_empty());

        let mut invalid = vec![b'a', 0xff, b'b'];
        assert_eq!(take_utf8(&mut invalid, false).0, "a\u{fffd}b");
    }

    #[tokio::test]
    async fn sends_output_as_it_arrives_rather_than_at_the_end() {
        let (mut writer, reader) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(16);
        let pumping = tokio::spawn(pump(reader, OutputStream::Stdout, Budget::default(), tx));

        writer.write_all(b"first\n").await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("first chunk sent early");
        assert_eq!(
            first,
            Some(RunEvent::Output {
                stream: OutputStream::Stdout,
                data: "first\n".into()
            })
        );

        writer.write_all(b"second\n").await.unwrap();
        drop(writer);
        pumping.await.unwrap();
        assert_eq!(
            rx.recv().await,
            Some(RunEvent::Output {
                stream: OutputStream::Stdout,
                data: "second\n".into()
            })
        );
    }

    #[tokio::test]
    async fn batches_rapid_small_writes() {
        let input: Vec<u8> = (0..1000).flat_map(|_| b"ab".to_vec()).collect();
        let (text, events, _) = collect(&input).await;
        assert_eq!(text.len(), 2000);
        assert_eq!(events, 1);
    }
}
