//! NDJSON request/response over the Herdr local socket.
//!
//! On Windows the endpoint is the named pipe `\\.\pipe\<socket path>`; on unix it
//! is a Unix domain socket at the socket path.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use serde_json::{Value, json};

/// A bidirectional byte stream to the Herdr server.
pub trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

/// An error returned by the Herdr server (`{"error":{"code","message"}}`).
#[derive(Debug, thiserror::Error)]
#[error("{code}: {message}")]
pub struct HerdrError {
    pub code: String,
    pub message: String,
}

#[cfg(windows)]
pub fn connect(socket: &Path) -> std::io::Result<Box<dyn Conn>> {
    let pipe = format!(r"\\.\pipe\{}", socket.display());
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)?;
    Ok(Box::new(f))
}

#[cfg(unix)]
pub fn connect(socket: &Path) -> std::io::Result<Box<dyn Conn>> {
    Ok(Box::new(std::os::unix::net::UnixStream::connect(socket)?))
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Write one request line; returns the request id.
pub fn send(conn: &mut dyn Conn, method: &str, params: Value) -> anyhow::Result<String> {
    let id = format!(
        "kitchen_{}",
        NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let mut line = serde_json::to_string(&json!({"id": id, "method": method, "params": params}))?;
    line.push('\n');
    conn.write_all(line.as_bytes())?;
    conn.flush()?;
    Ok(id)
}

/// Turn one response line into `result` or a `HerdrError`.
pub fn decode_response(line: &str) -> anyhow::Result<Value> {
    let v: Value = serde_json::from_str(line.trim())?;
    if let Some(err) = v.get("error") {
        anyhow::bail!(HerdrError {
            code: err
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .into(),
            message: err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
        });
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// Send one request and read one response line. Returns `result` or a `HerdrError`.
pub fn call(conn: &mut dyn Conn, method: &str, params: Value) -> anyhow::Result<Value> {
    send(conn, method, params)?;
    let mut reader = BufReader::new(conn);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        anyhow::bail!("herdr closed the connection during {method}");
    }
    decode_response(&line)
}

/// Read wait for an ordinary request: a hung server must not freeze the caller (the TUI).
pub const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// `call` with a bound on the wait for the response. The read runs on its own thread
/// (named pipes have no read timeout); on timeout the thread is left to finish or die
/// with the connection, and the caller gets an error.
pub fn call_timeout(
    mut conn: Box<dyn Conn>,
    method: &str,
    params: Value,
    timeout: std::time::Duration,
) -> anyhow::Result<Value> {
    send(conn.as_mut(), method, params)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(conn);
        let mut line = String::new();
        let _ = tx.send(reader.read_line(&mut line).map(|n| (n, line)));
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok((0, _))) => anyhow::bail!("herdr closed the connection during {method}"),
        Ok(Ok((_, line))) => decode_response(&line),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => anyhow::bail!("herdr did not answer {method} within {timeout:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Reads from a canned response, records what was written.
    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn duplex(resp: &str) -> Duplex {
        Duplex {
            input: Cursor::new(format!("{resp}\n").into_bytes()),
            output: vec![],
        }
    }

    #[test]
    fn call_roundtrip() {
        let mut d = duplex(r#"{"id":"x","result":{"type":"pong"}}"#);
        let r = call(&mut d, "ping", json!({})).unwrap();
        assert_eq!(r, json!({"type":"pong"}));
        let sent = String::from_utf8(d.output).unwrap();
        assert!(sent.ends_with('\n'));
        let v: Value = serde_json::from_str(sent.trim()).unwrap();
        assert_eq!(v["method"], "ping");
        assert!(v["id"].is_string());
    }

    #[test]
    fn call_maps_error() {
        let mut d = duplex(r#"{"id":"x","error":{"code":"not_found","message":"pane not found"}}"#);
        let e = call(&mut d, "pane.get", json!({"pane_id":"nope"})).unwrap_err();
        assert_eq!(e.to_string(), "not_found: pane not found");
        assert_eq!(e.downcast_ref::<HerdrError>().unwrap().code, "not_found");
    }

    /// A server that accepted the request and never answers.
    struct Hung;
    impl Read for Hung {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_secs(30));
            Ok(0)
        }
    }
    impl Write for Hung {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn read_times_out() {
        let t = std::time::Instant::now();
        let e = call_timeout(
            Box::new(Hung),
            "session.snapshot",
            json!({}),
            std::time::Duration::from_millis(200),
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("did not answer session.snapshot"),
            "{e}"
        );
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn timed_call_roundtrip() {
        let d = duplex(r#"{"id":"x","result":{"type":"pong"}}"#);
        let r = call_timeout(
            Box::new(d),
            "ping",
            json!({}),
            std::time::Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(r, json!({"type":"pong"}));
    }

    #[test]
    fn call_eof_is_error() {
        let mut d = Duplex {
            input: Cursor::new(vec![]),
            output: vec![],
        };
        assert!(call(&mut d, "ping", json!({})).is_err());
    }
}
