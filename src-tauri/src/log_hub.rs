use axum::response::sse::Event;
use futures_util::stream::{self, Stream};
use serde::Serialize;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

const MAX_LINES_PER_STREAM: usize = 2000;
const BROADCAST_CAPACITY: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSource {
    Proxy,
    Upstream,
    Http,
}

impl LogSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LogSource::Proxy => "proxy",
            LogSource::Upstream => "upstream",
            LogSource::Http => "http",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "proxy" => Some(LogSource::Proxy),
            "upstream" => Some(LogSource::Upstream),
            "http" => Some(LogSource::Http),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogEvent {
    pub source: LogSource,
    pub data: String,
}

#[derive(Serialize)]
struct LogEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    data: String,
    #[serde(skip)]
    _marker: std::marker::PhantomData<&'a ()>,
}

#[derive(Serialize)]
struct LogChunk<'a> {
    source: &'static str,
    data: &'a str,
}

#[derive(Default)]
struct LogBuffers {
    proxy: VecDeque<String>,
    upstream: VecDeque<String>,
    http: VecDeque<String>,
}

impl LogBuffers {
    fn queue_mut(&mut self, source: LogSource) -> &mut VecDeque<String> {
        match source {
            LogSource::Proxy => &mut self.proxy,
            LogSource::Upstream => &mut self.upstream,
            LogSource::Http => &mut self.http,
        }
    }

    fn queue(&self, source: LogSource) -> &VecDeque<String> {
        match source {
            LogSource::Proxy => &self.proxy,
            LogSource::Upstream => &self.upstream,
            LogSource::Http => &self.http,
        }
    }
}

#[derive(Clone)]
pub struct LogHub {
    buffers: Arc<Mutex<LogBuffers>>,
    tx: broadcast::Sender<LogEvent>,
}

impl Default for LogHub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            buffers: Arc::new(Mutex::new(LogBuffers::default())),
            tx,
        }
    }
}

fn format_sse_event(source: LogSource, data: &str) -> Event {
    let inner = serde_json::to_string(&LogChunk {
        source: source.as_str(),
        data,
    })
    .unwrap_or_default();
    let outer = serde_json::to_string(&LogEnvelope {
        kind: "logData",
        data: inner,
        _marker: std::marker::PhantomData,
    })
    .unwrap_or_default();
    Event::default().data(outer)
}

impl LogHub {
    pub fn push(&self, source: LogSource, line: impl Into<String>) {
        let mut msg = line.into();
        if !msg.ends_with('\n') {
            msg.push('\n');
        }
        if let Ok(mut guard) = self.buffers.lock() {
            let q = guard.queue_mut(source);
            if q.len() >= MAX_LINES_PER_STREAM {
                q.pop_front();
            }
            q.push_back(msg.clone());
        }
        let _ = self.tx.send(LogEvent { source, data: msg });
    }

    pub fn push_proxy(&self, msg: impl Into<String>) {
        self.push(LogSource::Proxy, msg);
    }

    pub fn push_upstream(&self, msg: impl Into<String>) {
        self.push(LogSource::Upstream, msg);
    }

    pub fn push_http(&self, msg: impl Into<String>) {
        self.push(LogSource::Http, msg);
    }

    pub fn subscribe_sse(
        &self,
        streams: Vec<LogSource>,
    ) -> impl Stream<Item = Result<Event, Infallible>> + Send + 'static {
        let active_streams = if streams.is_empty() {
            vec![LogSource::Proxy, LogSource::Upstream, LogSource::Http]
        } else {
            streams
        };

        let rx = self.tx.subscribe();
        let mut history_events: Vec<Result<Event, Infallible>> = Vec::new();
        if let Ok(guard) = self.buffers.lock() {
            for &src in &active_streams {
                let q = guard.queue(src);
                if q.is_empty() {
                    continue;
                }
                let mut combined = String::new();
                for item in q {
                    combined.push_str(item);
                }
                history_events.push(Ok(format_sse_event(src, &combined)));
            }
        }

        let live = BroadcastStream::new(rx).filter_map(move |res| match res {
            Ok(ev) if active_streams.contains(&ev.source) => {
                Some(Ok(format_sse_event(ev.source, &ev.data)))
            }
            _ => None,
        });

        stream::iter(history_events).chain(live)
    }
}
