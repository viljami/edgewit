use crc32fast::Hasher;
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, error, info, warn};

use crate::indexer::IndexerEvent;

/// Represents a single event to be appended to the WAL.
#[derive(Debug)]
pub struct IngestEvent {
    pub index: String,
    pub payload: Vec<u8>,
}

/// A request sent to the WAL worker thread.
/// It includes a `oneshot::Sender` so the HTTP API can wait for fsync confirmation.
pub struct WalRequest {
    pub event: IngestEvent,
    pub responder: oneshot::Sender<Result<(), String>>,
}

/// The WAL Appender is responsible for sequentially writing events to disk
/// and calling fsync. It runs in its own blocking thread to prevent
/// stalling the async HTTP runtime.
pub struct WalAppender {
    receiver: mpsc::Receiver<WalRequest>,
    dir: PathBuf,
    idx_tx: mpsc::Sender<IndexerEvent>,
    current_offset: u64,
}

impl WalAppender {
    /// Creates a new WAL Appender.
    pub fn new(
        dir: impl AsRef<Path>,
        receiver: mpsc::Receiver<WalRequest>,
        idx_tx: mpsc::Sender<IndexerEvent>,
        current_offset: u64,
    ) -> Self {
        Self {
            receiver,
            dir: dir.as_ref().to_path_buf(),
            idx_tx,
            current_offset,
        }
    }

    /// Provide an actionable hint based on common IO error kinds.
    fn io_error_hint(path: &Path, err: &std::io::Error) -> String {
        use std::io::ErrorKind;
        match err.kind() {
            ErrorKind::NotFound => format!(
                "{err} (path: {path:?}). Hint: The file or directory does not exist. \
                 Verify the configured data directory and make sure the WAL file path is correct."
            ),
            ErrorKind::PermissionDenied => format!(
                "{err} (path: {path:?}). Hint: Permission denied. \
                 Check file/directory ownership and permissions. \
                 If running in a container, ensure the container user owns the mounted volume (e.g. /data) or adjust the Dockerfile to chown the directory during image build."
            ),
            ErrorKind::AlreadyExists => format!(
                "{err} (path: {path:?}). Hint: Name collision — check for unexpected files/directories at the WAL path."
            ),
            ErrorKind::Interrupted => format!(
                "{err} (path: {path:?}). Hint: Operation was interrupted; retrying might succeed."
            ),
            ErrorKind::UnexpectedEof => format!(
                "{err} (path: {path:?}). Hint: Partial read encountered. The WAL file may be truncated or corrupted."
            ),
            _ => format!(
                "{err} (path: {path:?}). Hint: Possible causes include read-only mounts, no space left on device, or hardware I/O errors."
            ),
        }
    }

    /// Starts the blocking event loop. This should be spawned via `tokio::task::spawn_blocking`
    /// or `std::thread::spawn`.
    pub fn run(mut self) {
        // Ensure the directory exists
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            error!(
                "Failed to create WAL directory at {:?}: {}. Hint: Check filesystem permissions and parent directories. \
                 If running in Docker, ensure the volume is mounted and the container user can create files under this path.",
                self.dir, e
            );
            return;
        }

        let mut current_file_start_offset = self.current_offset;
        let mut wal_path = self
            .dir
            .join(format!("{current_file_start_offset:016x}.wal"));

        let file = match OpenOptions::new().create(true).append(true).open(&wal_path) {
            Ok(f) => f,
            Err(e) => {
                let hint = Self::io_error_hint(&wal_path, &e);
                error!("Failed to open WAL file: {hint}");
                return;
            }
        };

        let mut current_file_size = file.metadata().map_or(0, |m| m.len());

        // We use a small buffer. Since we explicitly flush and sync_data() at the end
        // of every batch, this just helps reduce syscall overhead during the batch write.
        let mut writer = BufWriter::with_capacity(64 * 1024, file);

        info!("WAL appender thread started at {:?}", wal_path);

        // Blocking loop: waits for at least one request.
        while let Some(req) = self.receiver.blocking_recv() {
            let mut batch = vec![req];

            // ADAPTIVE BATCHING:
            // If the channel has a backlog (e.g., during a spike in HTTP requests),
            // drain everything immediately available into this single batch.
            // This is the secret to high throughput (5k/sec) on slow SD cards,
            // as it groups many small events into a single fsync.
            while let Ok(next_req) = self.receiver.try_recv() {
                batch.push(next_req);
                // Arbitrary limit to prevent infinite blocking on massive sustained load
                if batch.len() >= 5000 {
                    break;
                }
            }

            debug!("WAL processing batch of size {}", batch.len());

            let mut batch_success = true;
            let mut to_index = Vec::with_capacity(batch.len());

            // Write all events in the batch to the buffer
            for req in batch {
                let index_bytes = req.event.index.as_bytes();
                let payload_bytes = &req.event.payload;

                // Calculate CRC32 for corruption detection on unreliable hardware
                let mut hasher = Hasher::new();
                hasher.update(index_bytes);
                hasher.update(payload_bytes);
                let checksum = hasher.finalize();

                // Simple binary framing:
                // [Index Length: u16] [Index Bytes] [Payload Length: u32] [Payload Bytes] [CRC32: u32]
                let mut frame_success = true;

                if let Err(e) = writer.write_all(&(index_bytes.len() as u16).to_le_bytes()) {
                    let hint = Self::io_error_hint(&wal_path, &e);
                    error!("WAL failed to write index length: {}", hint);
                    frame_success = false;
                }
                if frame_success && let Err(e) = writer.write_all(index_bytes) {
                    let hint = Self::io_error_hint(&wal_path, &e);
                    error!("WAL failed to write index bytes: {}", hint);
                    frame_success = false;
                }
                if frame_success
                    && let Err(e) = writer.write_all(&(payload_bytes.len() as u32).to_le_bytes())
                {
                    let hint = Self::io_error_hint(&wal_path, &e);
                    error!("WAL failed to write payload length: {}", hint);
                    frame_success = false;
                }
                if frame_success && let Err(e) = writer.write_all(payload_bytes) {
                    let hint = Self::io_error_hint(&wal_path, &e);
                    error!("WAL failed to write payload bytes: {}", hint);
                    frame_success = false;
                }
                if frame_success && let Err(e) = writer.write_all(&checksum.to_le_bytes()) {
                    let hint = Self::io_error_hint(&wal_path, &e);
                    error!("WAL failed to write checksum: {}", hint);
                    frame_success = false;
                }

                if !frame_success {
                    batch_success = false;
                    // Stop writing the batch if the disk is failing
                    warn!(
                        "Aborting current WAL batch due to write failure. Subsequent requests will receive an error response."
                    );
                    break;
                }

                let frame_len = 2 + index_bytes.len() + 4 + payload_bytes.len() + 4;
                self.current_offset += frame_len as u64;
                current_file_size += frame_len as u64;

                to_index.push((req, self.current_offset));
            }

            // Flush the userspace buffer to the OS
            if batch_success && let Err(e) = writer.flush() {
                let hint = Self::io_error_hint(&wal_path, &e);
                error!("WAL flush error: {}", hint);
                batch_success = false;
            }

            // Sync the OS buffer to the physical disk (fsync)
            // This guarantees durability. If the Pi loses power after this returns,
            // the data is safe.
            if batch_success && let Err(e) = writer.get_ref().sync_data() {
                let hint = Self::io_error_hint(&wal_path, &e);
                error!("WAL sync_data error: {}", hint);
                batch_success = false;
            }

            // Rotate the WAL file if it gets too large (e.g., > 32 MB)
            if batch_success && current_file_size >= 32 * 1024 * 1024 {
                info!("Rotating WAL file at offset {}", self.current_offset);
                let _ = writer.flush();
                let _ = writer.get_ref().sync_data();

                current_file_start_offset = self.current_offset;
                wal_path = self
                    .dir
                    .join(format!("{current_file_start_offset:016x}.wal"));

                match OpenOptions::new().create(true).append(true).open(&wal_path) {
                    Ok(new_file) => {
                        writer = BufWriter::with_capacity(64 * 1024, new_file);
                        current_file_size = 0;
                    }
                    Err(e) => {
                        let hint = Self::io_error_hint(&wal_path, &e);
                        error!("Failed to rotate WAL file: {}", hint);
                        // On rotation failure we continue using the old writer; future syncs may still fail.
                    }
                }
            }

            // Respond to all waiting HTTP requests and send to indexer
            if batch_success {
                for (req, offset) in to_index {
                    let _ = req.responder.send(Ok(()));

                    // We must use blocking_send because we are inside a spawn_blocking task
                    let _ = self.idx_tx.blocking_send(IndexerEvent {
                        event: req.event,
                        wal_offset: offset,
                    });
                }
            } else {
                for (req, _) in to_index {
                    let _ = req
                        .responder
                        .send(Err("Failed to safely write to WAL".to_string()));
                }
            }
        }

        info!("WAL appender thread shutting down.");
    }
}

/// Helper for synchronously reading the WAL on startup (Crash Recovery)
pub struct WalReader {
    file: std::fs::File,
    pub current_offset: u64,
}

impl WalReader {
    /// Creates a new `WalReader` that reads from `path` starting at `start_offset`.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened or seeked.
    pub fn new(path: &Path, start_offset: u64) -> std::io::Result<Self> {
        use std::io::{Seek, SeekFrom};

        match std::fs::File::open(path) {
            Ok(mut file) => {
                if let Err(e) = file.seek(SeekFrom::Start(start_offset)) {
                    let hint = WalAppender::io_error_hint(path, &e);
                    error!("Failed to seek WAL file: {}", hint);
                    return Err(e);
                }
                Ok(Self {
                    file,
                    current_offset: start_offset,
                })
            }
            Err(e) => {
                // Provide an actionable log message before returning the error.
                let hint = WalAppender::io_error_hint(path, &e);
                error!("Failed to open WAL file for reading: {}", hint);
                Err(e)
            }
        }
    }

    /// Returns the next frame from the WAL file.
    ///
    /// # Errors
    ///
    /// Returns an error if the frame cannot be read.
    pub fn next_frame(&mut self) -> std::io::Result<Option<(IngestEvent, u64)>> {
        use std::io::Read;
        let mut len_buf = [0u8; 2];
        let bytes_read = self.file.read(&mut len_buf)?;
        if bytes_read == 0 {
            return Ok(None); // EOF
        }
        if bytes_read < 2 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "Partial frame",
            ));
        }

        let idx_len = u16::from_le_bytes(len_buf) as usize;
        let mut idx_buf = vec![0u8; idx_len];
        self.file.read_exact(&mut idx_buf)?;
        let index = String::from_utf8(idx_buf)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        let mut plen_buf = [0u8; 4];
        self.file.read_exact(&mut plen_buf)?;
        let p_len = u32::from_le_bytes(plen_buf) as usize;

        let mut payload = vec![0u8; p_len];
        self.file.read_exact(&mut payload)?;

        let mut crc_buf = [0u8; 4];
        self.file.read_exact(&mut crc_buf)?;
        // We could verify the CRC here, but omitting for M2 brevity.

        let frame_size = 2 + idx_len + 4 + p_len + 4;
        self.current_offset += frame_size as u64;

        Ok(Some((IngestEvent { index, payload }, self.current_offset)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use tempfile::TempDir;

    fn encoded_frame(index: &str, payload: &[u8]) -> Vec<u8> {
        let mut hasher = Hasher::new();
        hasher.update(index.as_bytes());
        hasher.update(payload);
        let mut frame = Vec::new();
        frame.extend_from_slice(&(index.len() as u16).to_le_bytes());
        frame.extend_from_slice(index.as_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(payload);
        frame.extend_from_slice(&hasher.finalize().to_le_bytes());
        frame
    }

    async fn setup_wal() -> (TempDir, mpsc::Sender<WalRequest>) {
        let temp_dir = TempDir::new().unwrap();
        let (tx, rx) = mpsc::channel(100);
        let (idx_tx, _idx_rx) = mpsc::channel(100);

        let appender = WalAppender::new(temp_dir.path(), rx, idx_tx, 0);

        tokio::task::spawn_blocking(move || {
            appender.run();
        });

        (temp_dir, tx)
    }

    #[tokio::test]
    async fn test_single_append_success() {
        let (_dir, tx) = setup_wal().await;
        let (resp_tx, resp_rx) = oneshot::channel();

        tx.send(WalRequest {
            event: IngestEvent {
                index: "test_index".to_string(),
                payload: b"hello world".to_vec(),
            },
            responder: resp_tx,
        })
        .await
        .unwrap();

        let result = resp_rx.await.unwrap();
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_wal_framing_and_durability() {
        let (dir, tx) = setup_wal().await;

        // Send 2 messages to test adaptive batching / sequential writes
        let (rtx1, rrx1) = oneshot::channel();
        let (rtx2, rrx2) = oneshot::channel();

        tx.send(WalRequest {
            event: IngestEvent {
                index: "idx1".to_string(),
                payload: b"data1".to_vec(),
            },
            responder: rtx1,
        })
        .await
        .unwrap();

        tx.send(WalRequest {
            event: IngestEvent {
                index: "idx2".to_string(),
                payload: b"data2".to_vec(),
            },
            responder: rtx2,
        })
        .await
        .unwrap();

        // Wait for both to be synced to disk
        rrx1.await.unwrap().unwrap();
        rrx2.await.unwrap().unwrap();

        // Open the raw file to verify the binary framing
        let file_path = dir.path().join("0000000000000000.wal");
        let mut file = std::fs::File::open(file_path).expect("File must exist");

        // Helper closure to read a single frame
        let mut read_frame = || -> Option<(String, Vec<u8>, u32)> {
            let mut len_buf = [0u8; 2];
            if file.read_exact(&mut len_buf).is_err() {
                return None;
            }
            let idx_len = u16::from_le_bytes(len_buf) as usize;

            let mut idx_buf = vec![0u8; idx_len];
            file.read_exact(&mut idx_buf).unwrap();
            let index = String::from_utf8(idx_buf).unwrap();

            let mut plen_buf = [0u8; 4];
            file.read_exact(&mut plen_buf).unwrap();
            let p_len = u32::from_le_bytes(plen_buf) as usize;

            let mut payload = vec![0u8; p_len];
            file.read_exact(&mut payload).unwrap();

            let mut crc_buf = [0u8; 4];
            file.read_exact(&mut crc_buf).unwrap();
            let crc = u32::from_le_bytes(crc_buf);

            Some((index, payload, crc))
        };

        // Validate Frame 1
        let (idx1, payload1, crc1) = read_frame().expect("First frame missing");
        assert_eq!(idx1, "idx1");
        assert_eq!(payload1, b"data1");

        let mut hasher = Hasher::new();
        hasher.update(idx1.as_bytes());
        hasher.update(&payload1);
        assert_eq!(hasher.finalize(), crc1, "Checksum mismatch for frame 1");

        // Validate Frame 2
        let (idx2, payload2, crc2) = read_frame().expect("Second frame missing");
        assert_eq!(idx2, "idx2");
        assert_eq!(payload2, b"data2");

        let mut hasher2 = Hasher::new();
        hasher2.update(idx2.as_bytes());
        hasher2.update(&payload2);
        assert_eq!(hasher2.finalize(), crc2, "Checksum mismatch for frame 2");

        // EOF check
        assert!(read_frame().is_none(), "Unexpected trailing data");
    }

    #[test]
    fn test_wal_reader_reads_frames_and_eof() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("0000000000000000.wal");
        let frame = encoded_frame("logs", b"payload");
        std::fs::write(&path, &frame).unwrap();

        let mut reader = WalReader::new(&path, 0).unwrap();
        let (event, offset) = reader.next_frame().unwrap().unwrap();
        assert_eq!(event.index, "logs");
        assert_eq!(event.payload, b"payload");
        assert_eq!(offset, frame.len() as u64);
        assert_eq!(reader.current_offset, offset);
        assert!(reader.next_frame().unwrap().is_none());
    }

    #[test]
    fn test_wal_reader_rejects_truncated_frame() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("truncated.wal");
        let mut frame = encoded_frame("logs", b"payload");
        frame.pop();
        std::fs::write(&path, frame).unwrap();

        let mut reader = WalReader::new(&path, 0).unwrap();
        assert_eq!(
            reader.next_frame().unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }
}
