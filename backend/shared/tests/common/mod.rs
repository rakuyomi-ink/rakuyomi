#![allow(dead_code)]

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use shared::{
    model::SourceId,
    settings::Settings,
    source::{mangayomi::MangayomiSource, BlockingSource, Source, SourceBackend},
    source_collection::SourceCollection,
    source_manager::SourceManager,
    tls,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub type RouteResponse = (&'static str, &'static str, Vec<u8>);

pub fn html_route(content: &str, base: &str) -> RouteResponse {
    (
        "200 OK",
        "text/html; charset=utf-8",
        content
            .replace("127.0.0.1:PORT", base.trim_start_matches("http://"))
            .as_bytes()
            .to_vec(),
    )
}

#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Vec<u8>,
}

pub struct FixtureServer {
    base: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    _handle: std::thread::JoinHandle<()>,
}

impl FixtureServer {
    pub async fn start<F>(thread_name: &'static str, trailing_slash: bool, route: F) -> Self
    where
        F: Fn(&str, &str, &[u8], &str) -> RouteResponse + Send + Sync + 'static,
    {
        // Bind inside the server thread: a listener created on the test's
        // current-thread runtime would have its readiness tracked by that
        // runtime's driver, which is not polled while a synchronous plugin
        // invoke is running, so the accept loop would never fire.
        let (addr_tx, addr_rx) = tokio::sync::oneshot::channel::<SocketAddr>();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let route = Arc::new(route);
        let handle = {
            let requests = requests.clone();
            let route = route.clone();
            std::thread::Builder::new()
                .name(thread_name.to_string())
                .spawn(move || {
                    let runtime = tokio::runtime::Runtime::new().unwrap();
                    runtime.block_on(async move {
                        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                        let addr = listener.local_addr().unwrap();
                        let base = server_base_url(addr, trailing_slash);
                        let _ = addr_tx.send(addr);
                        loop {
                            let (stream, _peer) = match listener.accept().await {
                                Ok(ok) => ok,
                                Err(_) => break,
                            };
                            let requests = requests.clone();
                            let base = base.clone();
                            let route = route.clone();
                            tokio::spawn(async move {
                                handle_connection(stream, &requests, &base, route.as_ref()).await;
                            });
                        }
                    });
                })
                .unwrap()
        };
        let addr = addr_rx.await.unwrap();

        FixtureServer {
            base: server_base_url(addr, trailing_slash),
            requests,
            _handle: handle,
        }
    }

    pub fn base_url(&self) -> String {
        self.base.clone()
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn query_for(&self, path: &str) -> Option<String> {
        self.requests()
            .iter()
            .rfind(|r| r.path == path)
            .map(|r| r.query.clone())
    }
}

fn server_base_url(addr: SocketAddr, trailing_slash: bool) -> String {
    if trailing_slash {
        format!("http://{addr}/")
    } else {
        format!("http://{addr}")
    }
}

async fn handle_connection<F>(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<RecordedRequest>>>,
    base: &str,
    route: &F,
) where
    F: Fn(&str, &str, &[u8], &str) -> RouteResponse,
{
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = match stream.read(&mut tmp).await {
            Ok(n) if n > 0 => n,
            _ => break,
        };
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let header_end = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
        .unwrap_or(buf.len());
    let header_text = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let content_length: usize = lines
        .find_map(|l| {
            let lower = l.to_ascii_lowercase();
            lower
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse().ok())
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_length {
        let mut tmp = [0u8; 4096];
        let n = match stream.read(&mut tmp).await {
            Ok(n) if n > 0 => n,
            _ => break,
        };
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf
        .get(header_end..header_end + content_length)
        .unwrap_or_default()
        .to_vec();

    requests.lock().unwrap().push(RecordedRequest {
        method: method.clone(),
        path: path.clone(),
        query,
        body: body.clone(),
    });

    let (status, content_type, response) = route(&method, &path, &body, base);
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&response).await;
}

pub fn temp_sources_dir(prefix: &str, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "{prefix}-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // create_dir (not create_dir_all) fails instead of following a
    // pre-existing path or symlink at the predicted name.
    std::fs::create_dir(&dir).unwrap();
    dir
}

pub fn manager(dir: &Path) -> Arc<tokio::sync::Mutex<SourceManager>> {
    Arc::new(tokio::sync::Mutex::new(
        SourceManager::from_folder(dir.to_path_buf(), Settings::default()).unwrap(),
    ))
}

pub async fn download_aidoku_aix(index_url: &str, source_id: &str, dir: &Path) -> PathBuf {
    let client = tls::client_builder().build().unwrap();
    let index: serde_json::Value = client
        .get(index_url)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entry = index["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["id"].as_str() == Some(source_id))
        .unwrap_or_else(|| panic!("{source_id} not found in index"));
    let base = index_url
        .rsplit_once('/')
        .map(|(base, _)| base)
        .unwrap_or(index_url);
    let download_url = format!("{base}/{}", entry["downloadURL"].as_str().unwrap());
    let bytes = client
        .get(download_url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let file = dir.join(format!("{source_id}.aix"));
    std::fs::write(&file, bytes).unwrap();
    file
}

pub fn install_aidoku_source(
    manager: &mut SourceManager,
    source_id: &str,
    file: &Path,
    tag: &str,
) -> Source {
    let id = SourceId::new(source_id.to_string());
    let arc_manager = Arc::new(tokio::sync::Mutex::new(manager.clone()));
    manager
        .install_source(&id, std::fs::read(file).unwrap(), tag.into(), &arc_manager)
        .unwrap();
    manager.sources_by_id.get(&id).unwrap().clone()
}

pub fn aidoku_backend(source: &Source) -> std::sync::MutexGuard<'_, BlockingSource> {
    match &source.backend {
        SourceBackend::Aidoku(backend) => backend.lock().unwrap_or_else(|e| e.into_inner()),
        _ => panic!("not an aidoku source"),
    }
}

pub fn mangayomi(source: &Source) -> &MangayomiSource {
    match &source.backend {
        SourceBackend::Mangayomi(mangayomi) => mangayomi.as_ref(),
        _ => panic!("expected a MangaYomi source"),
    }
}

pub fn lock_manager(
    manager: &Arc<tokio::sync::Mutex<SourceManager>>,
) -> tokio::sync::MutexGuard<'_, SourceManager> {
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::block_in_place(|| manager.blocking_lock())
    } else {
        manager.blocking_lock()
    }
}

pub fn get_source(
    manager: &Arc<tokio::sync::Mutex<SourceManager>>,
    source_id: &SourceId,
) -> Source {
    lock_manager(manager)
        .get_by_id(source_id)
        .expect("source installed")
        .clone()
}

pub fn install(
    manager: &Arc<tokio::sync::Mutex<SourceManager>>,
    code: &str,
    metadata: &str,
) -> SourceId {
    let source_id = SourceId::new("638504049".to_string());
    lock_manager(manager)
        .install_mangayomi_source(&source_id, code, metadata, "MangaYomi".to_string(), manager)
        .unwrap();
    source_id
}
