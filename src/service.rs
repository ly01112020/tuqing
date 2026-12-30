use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{ConnectInfo, Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use tokio::{
    runtime::Runtime,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

use crate::codec::{Format, Mode, Source, Target};
const MAX_INPUT_BYTES: usize = 128 * 1024 * 1024;

const PORT: u16 = 8787;

pub struct Service {
    address: SocketAddr,
    runtime: Runtime,
}

impl Service {
    pub fn start() -> Result<Self> {
        let ip = if_addrs::get_if_addrs()
            .context("无法读取网络信息")?
            .into_iter()
            .filter(|adapter| adapter.is_oper_up())
            .find_map(|adapter| match adapter.ip() {
                IpAddr::V4(ip) if ip.is_private() => Some(ip),
                _ => None,
            })
            .context("未找到局域网 IPv4 地址，请连接 Wi-Fi 或有线局域网后重试")?;
        Self::bind(ip, PORT)
    }

    fn bind(ip: Ipv4Addr, port: u16) -> Result<Self> {
        let socket = match TcpListener::bind((ip, port)) {
            Err(error) if error.kind() == ErrorKind::AddrInUse => TcpListener::bind((ip, 0)),
            result => result,
        }
        .context("无法启动局域网服务")?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let listener = {
            let _guard = runtime.enter();
            tokio::net::TcpListener::from_std(socket)?
        };
        let app = Router::new()
            .route("/", get(|| async { Html(crate::UI) }))
            .route("/compress/{mode}/{extension}", post(compress))
            .route("/preview/{extension}", post(preview))
            .with_state(Arc::new(Semaphore::new(1)))
            .layer(middleware::from_fn_with_state(address, local_only));
        runtime.spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Ok(Self { address, runtime })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn stop(self) {
        // Close sockets without waiting on the UI thread for a running encoder.
        self.runtime.shutdown_timeout(Duration::from_millis(200));
    }
}

async fn local_only(
    State(address): State<SocketAddr>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    // Only the literal address shown on the desktop is a valid browser origin.
    let headers = request.headers();
    if !matches!(peer.ip(), IpAddr::V4(ip) if ip.is_private() || ip.is_loopback())
        || !headers
            .get(header::HOST)
            .is_some_and(|host| *host == address.to_string())
        || headers
            .get(header::ORIGIN)
            .is_some_and(|origin| *origin != format!("http://{address}"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; connect-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'",
    ));
    response
}

type HttpError = (StatusCode, String);

async fn upload(
    capacity: Arc<Semaphore>,
    request: Request,
) -> Result<(Bytes, OwnedSemaphorePermit), HttpError> {
    if !request
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v == "application/octet-stream")
    {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "不支持的上传类型".into(),
        ));
    }
    let too_large = || {
        (
            StatusCode::PAYLOAD_TOO_LARGE,
            "单张图片不能超过 128 MiB".to_owned(),
        )
    };
    if request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|len| len > MAX_INPUT_BYTES as u64)
    {
        return Err(too_large());
    }

    // Acquire before reading the body so queued uploads do not accumulate in memory.
    let permit = timeout(Duration::from_secs(60), capacity.acquire_owned())
        .await
        .map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "服务繁忙，请稍后重试".into(),
            )
        })?
        .expect("the compression semaphore is never closed");
    let bytes = timeout(
        Duration::from_secs(120),
        to_bytes(request.into_body(), MAX_INPUT_BYTES),
    )
    .await
    .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "上传超时，请重试".into()))?
    .map_err(|_| too_large())?;
    Ok((bytes, permit))
}

async fn preview(
    State(capacity): State<Arc<Semaphore>>,
    Path(extension): Path<String>,
    request: Request,
) -> Result<Response, HttpError> {
    let format = Format::from_extension(&extension)
        .filter(|f| f.is_heif())
        .ok_or_else(|| {
            (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "不支持的预览格式".into(),
            )
        })?;
    let (bytes, permit) = upload(capacity, request).await?;
    let png = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::codec::preview_png(&bytes, format, Source::Upload)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "预览失败".to_owned()))?
    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

async fn compress(
    State(capacity): State<Arc<Semaphore>>,
    Path((mode, extension)): Path<(String, String)>,
    request: Request,
) -> Result<Response, (StatusCode, String)> {
    let mode =
        Mode::parse(&mode).ok_or_else(|| (StatusCode::BAD_REQUEST, "未知压缩模式".to_owned()))?;
    let target = match request.uri().query() {
        None => Target::Original,
        Some(query) => query
            .strip_prefix("to=")
            .and_then(Target::parse)
            .ok_or_else(|| (StatusCode::BAD_REQUEST, "不支持的输出格式".to_owned()))?,
    };
    let format = Format::from_extension(&extension).ok_or_else(|| {
        (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "请选择 PNG、JPEG、WebP、HEIC、HEIF、AVIF 或 SVG 图片".into(),
        )
    })?;
    let (bytes, permit) = upload(capacity, request).await?;
    let (output, result) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Source::Upload.export(&bytes, format, mode, target)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "图片处理失败".into()))?
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

    let mut response = result.bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(output.mime()),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment"),
    );
    headers.insert("x-image-width", result.width.into());
    headers.insert("x-image-height", result.height.into());
    headers.insert(
        "x-output-extension",
        HeaderValue::from_static(output.extension()),
    );
    if let Some(score) = result.score {
        headers.insert(
            "x-image-score",
            HeaderValue::from_str(&format!("{score:.2}")).unwrap(),
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    fn request(server: &Service, route: &str, headers: &str, body: &[u8]) -> (String, Vec<u8>) {
        let mut stream = TcpStream::connect(server.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "{route} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n{headers}\r\n",
            server.address
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut bytes = vec![];
        stream.read_to_end(&mut bytes).unwrap();
        let end = bytes.windows(4).position(|s| s == b"\r\n\r\n").unwrap() + 4;
        (
            String::from_utf8(bytes[..end].to_vec()).unwrap(),
            bytes[end..].to_vec(),
        )
    }

    #[test]
    fn smart_upload_headers_describe_the_winning_bytes() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let input = include_bytes!("../assets/yangmei-96.png");
        let (fmt, expected) =
            Source::Upload.export(input, Format::Png, Mode::Balanced, Target::Smart)?;
        let (headers, body) = request(
            &server,
            "POST /compress/balanced/png?to=smart",
            &format!(
                "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
                input.len()
            ),
            input,
        );
        assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
        assert!(headers.contains(&format!("content-type: {}", fmt.mime())));
        assert!(headers.contains(&format!("x-output-extension: {}", fmt.extension())));
        assert_eq!(body, expected.bytes);
        Ok(())
    }

    #[test]
    fn heif_download_and_preview_have_separate_content_types() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let input = include_bytes!("../assets/yangmei-96.png");
        let header = |len: usize| {
            format!("Content-Type: application/octet-stream\r\nContent-Length: {len}\r\n")
        };
        for ext in ["heic", "heif", "avif"] {
            let (headers, result) = request(
                &server,
                &format!("POST /compress/balanced/png?to={ext}"),
                &header(input.len()),
                input,
            );
            assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
            assert!(headers.contains(&format!("content-type: image/{ext}")));
            assert!(headers.contains(&format!("x-output-extension: {ext}")));
            assert_eq!(&result[4..8], b"ftyp");
            let (headers, preview) = request(
                &server,
                &format!("POST /preview/{ext}"),
                &header(result.len()),
                &result,
            );
            assert!(headers.contains("content-type: image/png"));
            assert!(preview.starts_with(b"\x89PNG\r\n\x1a\n"));
            let (headers, output) = request(
                &server,
                &format!("POST /compress/lossless/{ext}?to=webp"),
                &header(result.len()),
                &result,
            );
            assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
            assert_eq!(image::guess_format(&output)?, image::ImageFormat::WebP);
        }
        Ok(())
    }

    #[test]
    fn converts_web_download_with_matching_mime() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let input = include_bytes!("../assets/yangmei-96.png");
        let h = format!(
            "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            input.len()
        );
        let (headers, bytes) = request(&server, "POST /compress/balanced/png?to=webp", &h, input);
        assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
        assert!(
            headers.contains("content-type: image/webp")
                && headers.contains("x-output-extension: webp")
        );
        assert_eq!(image::guess_format(&bytes)?, image::ImageFormat::WebP);
        assert!(
            request(&server, "POST /compress/visual/png?to=bad", &h, input)
                .0
                .starts_with("HTTP/1.1 400")
        );
        Ok(())
    }
    #[test]
    fn serves_ui_and_compresses_in_memory() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let (headers, page) = request(&server, "GET /", "", &[]);
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("cache-control: no-store"));
        assert_eq!(page, crate::UI.as_bytes());
        let input = include_bytes!("../assets/yangmei-96.png");
        let headers = format!(
            "Origin: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            server.url(),
            input.len()
        );
        let (headers, bytes) = request(&server, "POST /compress/auto/png", &headers, input);
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("content-type: image/png"));
        assert!(headers.contains("x-image-width: 96"));
        assert!(headers.contains("content-disposition: attachment"));
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(bytes.len() < input.len());
        let address = server.address;
        server.stop();
        assert!(TcpStream::connect_timeout(&address, Duration::from_millis(150)).is_err());
        Ok(())
    }

    #[test]
    fn returns_vector_download_for_svg() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let input = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path id="unused" d="M0 0h8"/></svg>"#;
        let headers = format!(
            "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            input.len()
        );
        for mode in ["high", "balanced", "extreme", "auto", "compact", "lossless"] {
            let (headers, result) = request(
                &server,
                &format!("POST /compress/{mode}/svg"),
                &headers,
                input,
            );
            assert!(headers.starts_with("HTTP/1.1 200"));
            assert!(headers.contains("content-type: image/svg+xml"));
            assert!(headers.contains("x-image-width: 40"));
            assert!(headers.contains("x-image-height: 20"));
            assert_eq!(result,br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M0 0h8"/></svg>"#);
        }
        server.stop();
        Ok(())
    }

    #[test]
    fn rejects_foreign_origins_invalid_images_and_oversized_uploads() -> Result<()> {
        let server = Service::bind(Ipv4Addr::LOCALHOST, 0)?;
        let post = "POST /compress/auto/png";
        assert!(
            request(&server, "GET /", "Origin: http://example.invalid\r\n", &[])
                .0
                .starts_with("HTTP/1.1 403")
        );
        assert!(
            request(&server, "GET /files", "", &[])
                .0
                .starts_with("HTTP/1.1 404")
        );
        assert!(
            request(&server, post, "Content-Type: text/plain\r\n", &[])
                .0
                .starts_with("HTTP/1.1 415")
        );
        let headers = "Content-Type: application/octet-stream\r\nContent-Length: 3\r\n";
        assert!(
            request(&server, post, headers, b"bad")
                .0
                .starts_with("HTTP/1.1 422")
        );
        let large = format!(
            "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            MAX_INPUT_BYTES + 1
        );
        assert!(
            request(&server, post, &large, &[])
                .0
                .starts_with("HTTP/1.1 413")
        );
        server.stop();
        Ok(())
    }
}
