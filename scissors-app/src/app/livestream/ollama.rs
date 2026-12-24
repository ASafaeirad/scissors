//! A minimal client for the Ollama service on this computer. Only loopback addresses are used,
//! so a transcript can never leave the machine.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    sync::Weak,
    time::Duration,
};

const DEFAULT_ADDRESS: &str = "127.0.0.1:11434";
/// Tokens a request can hold. Transcript chunks are sized to fit with room for the answer.
const CONTEXT: u32 = 4096;
/// The longest answer. Structured answers can otherwise repeat without end.
const ANSWER: u32 = 1200;

#[derive(Debug)]
pub(super) enum Failure {
    /// The work was canceled or paused.
    Interrupted,
    /// Ollama does not answer.
    Offline,
    /// Ollama stopped generation at the output or repetition limit.
    OutputLimit,
    Failed(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::ConnectionRefused {
            Self::Offline
        } else {
            Self::Failed(error.to_string())
        }
    }
}

/// `OLLAMA_HOST` as an address to connect to. Anything but this computer falls back to the
/// default.
fn address(host: Option<&str>) -> SocketAddr {
    let fallback = || DEFAULT_ADDRESS.parse().expect("a valid address");
    let Some(host) = host.map(str::trim).filter(|host| !host.is_empty()) else {
        return fallback();
    };
    let host = host.strip_prefix("http://").unwrap_or(host);
    let host = host.trim_end_matches('/');
    let host = if host.starts_with(':') {
        format!("127.0.0.1{host}")
    } else if host.contains(':') {
        host.to_owned()
    } else {
        format!("{host}:11434")
    };
    // 0.0.0.0 is where the service listens, not somewhere to connect to.
    let host = host.replace("0.0.0.0", "127.0.0.1");
    host.to_socket_addrs()
        .ok()
        .and_then(|mut found| found.find(|address| address.ip().is_loopback()))
        .unwrap_or_else(fallback)
}

/// Sends a request and returns the body after a successful status line.
fn send(method: &str, path: &str, body: Option<&Value>) -> Result<BufReader<TcpStream>, Failure> {
    let host = std::env::var("OLLAMA_HOST").ok();
    let mut stream = TcpStream::connect_timeout(&address(host.as_deref()), Duration::from_secs(2))
        .map_err(|_| Failure::Offline)?;
    let body = body.map(Value::to_string).unwrap_or_default();
    // HTTP/1.0 answers come unchunked and end when the connection closes.
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    Ok(BufReader::new(stream))
}

/// Reads lines while `active` is held. The short timeout lets a pause take effect while the
/// model is still thinking.
fn each_line<T>(
    reader: &mut BufReader<TcpStream>,
    active: &Weak<T>,
    mut handle: impl FnMut(&str) -> Result<(), Failure>,
) -> Result<(), Failure> {
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(300)))?;
    let mut line = Vec::new();
    let mut head = true;
    let mut status = None;
    loop {
        if active.strong_count() == 0 {
            return Err(Failure::Interrupted);
        }
        let ended = match reader.read_until(b'\n', &mut line) {
            Ok(0) => true,
            Ok(_) => !line.ends_with(b"\n"),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let text = String::from_utf8_lossy(&line).trim().to_owned();
        line.clear();
        if head {
            if status.is_none() {
                let code = text.split_whitespace().nth(1);
                status = code.and_then(|code| code.parse::<u16>().ok());
            }
            head = !text.is_empty();
        } else if !text.is_empty() {
            if status != Some(200) {
                return Err(Failure::Failed(text));
            }
            handle(&text)?;
        }
        if ended {
            return if status == Some(200) {
                Ok(())
            } else {
                Err(Failure::Failed("Ollama refused the request".into()))
            };
        }
    }
}

/// Names of the installed models.
pub(super) fn models() -> Result<Vec<String>, Failure> {
    #[derive(Deserialize)]
    struct Tags {
        models: Vec<Tag>,
    }
    #[derive(Deserialize)]
    struct Tag {
        name: String,
    }
    let mut reader = send("GET", "/api/tags", None)?;
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut text = String::new();
    reader.read_to_string(&mut text)?;
    let (_, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| Failure::Failed("Ollama sent no answer".into()))?;
    let tags: Tags =
        serde_json::from_str(body).map_err(|error| Failure::Failed(error.to_string()))?;
    Ok(tags.models.into_iter().map(|tag| tag.name).collect())
}

/// Whether `models` has `name`. Ollama lists an untagged name as `:latest`.
pub(super) fn holds(models: &[String], name: &str) -> bool {
    models
        .iter()
        .any(|model| model == name || model.strip_suffix(":latest") == Some(name))
}

/// Asks the model for an answer that follows `schema`.
pub(super) fn ask<T>(
    model: &str,
    system: &str,
    prompt: &str,
    schema: &Value,
    active: &Weak<T>,
) -> Result<String, Failure> {
    if active.strong_count() == 0 {
        return Err(Failure::Interrupted);
    }
    let mut reader = send(
        "POST",
        "/api/chat",
        Some(&json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": prompt},
            ],
            "stream": true,
            "think": false,
            "format": schema,
            "keep_alive": "10m",
            "options": {"temperature": 0, "num_ctx": CONTEXT, "num_predict": ANSWER},
        })),
    )?;
    receive(&mut reader, active)
}

fn receive<T>(reader: &mut BufReader<TcpStream>, active: &Weak<T>) -> Result<String, Failure> {
    #[derive(Deserialize)]
    struct Part {
        #[serde(default)]
        done: bool,
        done_reason: Option<String>,
        #[serde(default)]
        message: Option<Message>,
        #[serde(default)]
        error: Option<String>,
    }
    #[derive(Deserialize)]
    struct Message {
        #[serde(default)]
        content: String,
    }
    let mut complete = false;
    let mut answer = String::new();
    each_line(reader, active, |line| {
        let part: Part =
            serde_json::from_str(line).map_err(|error| Failure::Failed(error.to_string()))?;
        if let Some(error) = part.error {
            // Ollama reports runaway repetition as a stream error instead of a final frame.
            if error.contains("token repeat limit reached") {
                return Err(Failure::OutputLimit);
            }
            return Err(Failure::Failed(error));
        }
        if !complete && part.done && part.done_reason.as_deref() == Some("length") {
            return Err(Failure::OutputLimit);
        }
        if complete
            || part
                .done_reason
                .as_deref()
                .is_some_and(|reason| reason != "stop")
        {
            return Err(Failure::Failed(
                "The answer ended early. Resume to retry this part.".into(),
            ));
        }
        complete = part.done;
        answer.push_str(&part.message.map(|it| it.content).unwrap_or_default());
        Ok(())
    })?;
    if !complete {
        return Err(Failure::Failed(
            "The answer was interrupted. Resume to retry this part.".into(),
        ));
    }
    Ok(answer)
}

/// Frees the model's memory, so speech recognition has the graphics card to itself.
pub(super) fn unload(model: &str) {
    let request = json!({"model": model, "keep_alive": 0});
    if let Ok(mut reader) = send("POST", "/api/generate", Some(&request)) {
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(10)));
        let _ = io::copy(&mut reader, &mut io::sink());
    }
}

/// Downloads a model through Ollama, reporting the completed fraction.
pub(super) fn pull<T>(model: &str, active: &Weak<T>, report: impl Fn(f32)) -> Result<(), Failure> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Part {
        total: u64,
        completed: u64,
        error: Option<String>,
    }
    let mut reader = send("POST", "/api/pull", Some(&json!({"model": model})))?;
    // The weights are by far the largest layer. Later small ones must not reset the bar.
    let mut largest = 0;
    each_line(&mut reader, active, |line| {
        let part: Part = serde_json::from_str(line).unwrap_or_default();
        if let Some(error) = part.error {
            return Err(Failure::Failed(error));
        }
        if part.total > 0 && part.total >= largest {
            largest = part.total;
            report(crate::numeric::f64_to_f32(
                crate::numeric::u64_to_f64(part.completed) / crate::numeric::u64_to_f64(part.total),
            ));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, sync::Arc};

    #[test]
    fn only_this_computer_is_ever_contacted() {
        for (host, expected) in [
            (None, DEFAULT_ADDRESS),
            (Some(""), DEFAULT_ADDRESS),
            (Some("127.0.0.1:4080"), "127.0.0.1:4080"),
            (Some("http://0.0.0.0:4080/"), "127.0.0.1:4080"),
            (Some(":4080"), "127.0.0.1:4080"),
            (Some("127.0.0.1"), DEFAULT_ADDRESS),
            (Some("192.0.2.1:4080"), DEFAULT_ADDRESS),
        ] {
            assert_eq!(address(host).to_string(), expected, "{host:?}");
        }
    }

    #[test]
    fn untagged_names_match_the_latest_tag() {
        let models = ["gemma4:12b-it-qat".to_owned(), "other:latest".to_owned()];
        assert!(holds(&models, "gemma4:12b-it-qat"));
        assert!(holds(&models, "other"));
        assert!(!holds(&models, "gemma4"));
    }

    fn serve(answer: &'static str) -> BufReader<TcpStream> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
        });
        BufReader::new(TcpStream::connect(address).unwrap())
    }

    #[test]
    fn answers_are_read_line_by_line_and_errors_are_kept() {
        let active = Arc::new(());
        let mut reader = serve("HTTP/1.0 200 OK\r\nX: y\r\n\r\n{\"a\":1}\n{\"a\":2}");
        let mut lines = Vec::new();
        each_line(&mut reader, &Arc::downgrade(&active), |line| {
            lines.push(line.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(lines, ["{\"a\":1}", "{\"a\":2}"]);

        let mut reader = serve("HTTP/1.0 404 Not Found\r\n\r\n{\"error\":\"missing\"}");
        let result = each_line(&mut reader, &Arc::downgrade(&active), |_| Ok(()));
        assert!(matches!(result, Err(Failure::Failed(text)) if text.contains("missing")));
    }

    #[test]
    fn streaming_requires_a_successful_final_message() {
        let active = Arc::new(());
        for body in [
            "HTTP/1.0 200 OK\r\n\r\n{\"message\":{\"content\":\"{}\"}}",
            "HTTP/1.0 200 OK\r\n\r\n{\"done\":true,\"done_reason\":\"other\"}",
        ] {
            assert!(matches!(
                receive(&mut serve(body), &Arc::downgrade(&active)),
                Err(Failure::Failed(_))
            ));
        }
        for body in [
            "HTTP/1.0 200 OK\r\n\r\n{\"message\":{\"content\":\"{}\"}}\n{\"done\":true,\"done_reason\":\"length\"}",
            "HTTP/1.0 200 OK\r\n\r\n{\"error\":\"prediction aborted, token repeat limit reached\"}",
        ] {
            assert!(matches!(
                receive(&mut serve(body), &Arc::downgrade(&active)),
                Err(Failure::OutputLimit)
            ));
        }
        let mut reader = serve(
            "HTTP/1.0 200 OK\r\n\r\n{\"message\":{\"content\":\"{}\"}}\n{\"done\":true,\"done_reason\":\"stop\"}",
        );
        assert_eq!(
            receive(&mut reader, &Arc::downgrade(&active)).unwrap(),
            "{}"
        );
    }

    #[test]
    fn dropping_the_scan_stops_a_request() {
        let mut reader = serve("HTTP/1.0 200 OK\r\n\r\n");
        let result = each_line(&mut reader, &Weak::<()>::new(), |_| Ok(()));
        assert!(matches!(result, Err(Failure::Interrupted)));
    }
}
