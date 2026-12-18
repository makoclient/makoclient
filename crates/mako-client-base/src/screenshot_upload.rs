use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use mako_http::StatusCode;
use mako_http::header::CONTENT_TYPE;
use mako_render::Screenshot;
use serde::Deserialize;

use crate::links;
use crate::screenshot_panel::Publisher;

pub const UPLOAD_URL: Option<&str> = option_env!("MAKO_SHOTS_URL");
pub const NOT_AVAILABLE: &str = "Publishing is not available yet";

const MAX_PNG: usize = 8 * 1024 * 1024;
const MAX_REPLY: u64 = 4096;
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const KEPT_CHUNKS: [[u8; 4]; 5] = [*b"IHDR", *b"PLTE", *b"tRNS", *b"IDAT", *b"IEND"];

#[derive(Deserialize)]
struct Reply {
    url: String,
}

pub fn endpoint(enabled: bool) -> Option<&'static str> {
    endpoint_from(UPLOAD_URL, enabled)
}

fn endpoint_from(url: Option<&'static str>, enabled: bool) -> Option<&'static str> {
    url.filter(|url| {
        enabled && url.to_ascii_lowercase().starts_with("https://") && links::is_allowed(url)
    })
}

pub fn publisher(endpoint: Option<&str>) -> Option<Publisher> {
    let endpoint = endpoint?.to_owned();
    Some(Arc::new(move |shot: &Screenshot| publish(&endpoint, shot)))
}

pub fn publish(endpoint: &str, shot: &Screenshot) -> Result<String, String> {
    let prepare = || "Cannot prepare the picture".to_owned();
    let png = crate::screenshot::png_bytes(shot).map_err(|error| {
        log::warn!("cannot encode the screenshot: {error:#}");
        prepare()
    })?;
    let png = strip_metadata(&png).ok_or_else(prepare)?;
    upload(endpoint, png)
}

pub fn strip_metadata(png: &[u8]) -> Option<Vec<u8>> {
    let mut rest = png.strip_prefix(&SIGNATURE)?;
    let mut out = Vec::with_capacity(png.len());
    out.extend_from_slice(&SIGNATURE);
    let mut first = true;
    loop {
        let (head, tail) = rest.split_first_chunk::<8>()?;
        let (length, kind) = head.split_at(4);
        let length = u32::from_be_bytes(length.try_into().ok()?);
        let kind: [u8; 4] = kind.try_into().ok()?;
        if length > i32::MAX as u32 || (first && kind != *b"IHDR") {
            return None;
        }
        first = false;
        let body = (length as usize).checked_add(4)?;
        if tail.len() < body {
            return None;
        }
        if KEPT_CHUNKS.contains(&kind) {
            out.extend_from_slice(head);
            out.extend_from_slice(&tail[..body]);
        }
        if kind == *b"IEND" {
            return Some(out);
        }
        rest = &tail[body..];
    }
}

pub fn upload(endpoint: &str, png: Vec<u8>) -> Result<String, String> {
    if png.len() > MAX_PNG {
        return Err("The picture is too large".into());
    }
    let client = mako_http::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(mako_http::redirect::Policy::none())
        .build()
        .map_err(|error| {
            log::warn!("cannot start the screenshot upload: {error}");
            "Cannot start the upload".to_owned()
        })?;
    let response = client
        .post(endpoint)
        .header(CONTENT_TYPE, "image/png")
        .body(png)
        .send()
        .map_err(|error| {
            log::warn!("screenshot upload failed: {error}");
            "Cannot reach the server".to_owned()
        })?;
    let status = response.status();
    if !status.is_success() {
        log::warn!("screenshot upload refused: HTTP {status}");
        return Err(match status {
            StatusCode::TOO_MANY_REQUESTS => "Too many uploads, wait".into(),
            StatusCode::PAYLOAD_TOO_LARGE => "The picture is too large".into(),
            other => format!("Upload failed (HTTP {})", other.as_u16()),
        });
    }
    let mut body = Vec::new();
    response
        .take(MAX_REPLY + 1)
        .read_to_end(&mut body)
        .map_err(|error| {
            log::warn!("cannot read the upload reply: {error}");
            "The upload was interrupted".to_owned()
        })?;
    if body.len() as u64 > MAX_REPLY {
        return Err("Invalid server reply".into());
    }
    let reply: Reply =
        serde_json::from_slice(&body).map_err(|_| "Invalid server reply".to_owned())?;
    if !links::is_allowed(&reply.url) {
        return Err("Invalid server reply".into());
    }
    Ok(reply.url)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread::JoinHandle;

    use super::*;

    fn test_png() -> Vec<u8> {
        let shot = Screenshot {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        crate::screenshot::png_bytes(&shot).unwrap()
    }

    fn read_request(stream: &mut TcpStream) -> Vec<u8> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut data = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap_or(0);
            if count == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..count]);
            if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= end + 4 + length {
                    break;
                }
            }
        }
        data
    }

    fn serve(status: &str, body: String) -> (String, JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        let status = status.to_owned();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
            request
        });
        (endpoint, handle)
    }

    #[test]
    fn a_png_is_posted_with_no_extra_identifying_headers_and_the_link_is_returned() {
        let png = test_png();
        let (endpoint, server) = serve(
            "201 Created",
            r#"{"url":"http://127.0.0.1:1/abcdefghijklmnopqrstuv","expires_in":86400}"#.into(),
        );
        let link = upload(&endpoint, png.clone()).unwrap();
        assert_eq!(link, "http://127.0.0.1:1/abcdefghijklmnopqrstuv");
        let request = server.join().unwrap();
        let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
        assert!(head.starts_with("post /upload http/1.1"));
        assert!(head.contains("content-type: image/png"));
        for forbidden in ["cookie", "authorization", "referer", "x-"] {
            assert!(
                !head.lines().skip(1).any(|line| line.starts_with(forbidden)),
                "unexpected header {forbidden}"
            );
        }
        assert_eq!(&request[end + 4..], png.as_slice());
        assert_eq!(&request[end + 4..end + 8], b"\x89PNG");
    }

    #[test]
    fn server_errors_become_short_messages() {
        let (endpoint, server) = serve(
            "429 Too Many Requests",
            r#"{"error":"rate_limited"}"#.into(),
        );
        assert_eq!(
            upload(&endpoint, test_png()),
            Err("Too many uploads, wait".into())
        );
        let _ = server.join();
        let (endpoint, server) = serve("413 Payload Too Large", String::new());
        assert_eq!(
            upload(&endpoint, test_png()),
            Err("The picture is too large".into())
        );
        let _ = server.join();
        let (endpoint, server) = serve("500 Internal Server Error", String::new());
        assert_eq!(
            upload(&endpoint, test_png()),
            Err("Upload failed (HTTP 500)".into())
        );
        let _ = server.join();
    }

    #[test]
    fn invalid_replies_are_refused() {
        for body in [
            "not json".to_owned(),
            r#"{"url":"javascript:alert(1)"}"#.to_owned(),
            r#"{"url":"https://a b"}"#.to_owned(),
            r#"{"other":1}"#.to_owned(),
            format!(r#"{{"url":"https://x.test/{}"}}"#, "a".repeat(5000)),
        ] {
            let (endpoint, server) = serve("200 OK", body);
            assert_eq!(
                upload(&endpoint, test_png()),
                Err("Invalid server reply".into())
            );
            let _ = server.join();
        }
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let (endpoint, server) = serve("302 Found", String::new());
        assert_eq!(
            upload(&endpoint, test_png()),
            Err("Upload failed (HTTP 302)".into())
        );
        let _ = server.join();
    }

    #[test]
    fn an_unreachable_server_gives_a_short_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        drop(listener);
        assert_eq!(
            upload(&endpoint, test_png()),
            Err("Cannot reach the server".into())
        );
    }

    #[test]
    fn a_picture_over_the_limit_is_not_sent() {
        assert_eq!(
            upload("http://127.0.0.1:1/upload", vec![0; MAX_PNG + 1]),
            Err("The picture is too large".into())
        );
    }

    #[test]
    fn publishing_needs_both_the_setting_and_an_https_url() {
        let url = Some("https://shots.example/upload");
        assert_eq!(endpoint_from(url, true), url);
        assert_eq!(endpoint_from(url, false), None);
        assert_eq!(endpoint_from(None, true), None);
        assert_eq!(
            endpoint_from(Some("http://shots.example/upload"), true),
            None
        );
        assert_eq!(endpoint_from(Some("https://a b/upload"), true), None);
        assert_eq!(endpoint_from(Some(""), true), None);
        assert!(publisher(None).is_none());
        assert!(publisher(endpoint(false)).is_none());
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
        out
    }

    fn chunk_kinds(png: &[u8]) -> Vec<[u8; 4]> {
        let mut kinds = Vec::new();
        let mut rest = &png[8..];
        while rest.len() >= 12 {
            let length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let kind: [u8; 4] = rest[4..8].try_into().unwrap();
            kinds.push(kind);
            if kind == *b"IEND" {
                break;
            }
            rest = &rest[12 + length..];
        }
        kinds
    }

    fn with_metadata(png: &[u8]) -> Vec<u8> {
        let ihdr_end = 8 + 12 + 13;
        let mut out = png[..ihdr_end].to_vec();
        out.extend(chunk(b"tEXt", b"Author\0Steve"));
        out.extend(chunk(b"iTXt", b"Comment\0\0\0\0\0token"));
        out.extend(chunk(b"eXIf", b"MM\0*"));
        out.extend(chunk(b"tIME", &[7, 234, 11, 23, 14, 2, 0]));
        out.extend_from_slice(&png[ihdr_end..png.len() - 12]);
        out.extend(chunk(b"zTXt", b"Software\0\0x"));
        out.extend_from_slice(&png[png.len() - 12..]);
        out.extend_from_slice(b"trailing bytes");
        out
    }

    #[test]
    fn metadata_chunks_are_removed_and_the_picture_stays_the_same() {
        let clean = test_png();
        assert_eq!(chunk_kinds(&clean), [*b"IHDR", *b"IDAT", *b"IEND"]);
        let tagged = with_metadata(&clean);
        assert_eq!(chunk_kinds(&tagged).len(), 8);
        let stripped = strip_metadata(&tagged).unwrap();
        assert_eq!(stripped, clean);
        assert!(!stripped.windows(5).any(|w| w == b"Steve"));
        let image = mako_assets::decode_png(&stripped).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(strip_metadata(&clean).unwrap(), clean);
    }

    #[test]
    fn broken_pngs_are_refused() {
        let clean = test_png();
        let mut no_ihdr = SIGNATURE.to_vec();
        no_ihdr.extend(chunk(b"tEXt", b"a\0b"));
        no_ihdr.extend_from_slice(&clean[8..]);
        let mut huge = SIGNATURE.to_vec();
        huge.extend_from_slice(&u32::MAX.to_be_bytes());
        huge.extend_from_slice(b"IHDR");
        for bad in [
            Vec::new(),
            b"not a png".to_vec(),
            clean[..clean.len() - 12].to_vec(),
            clean[..clean.len() - 1].to_vec(),
            SIGNATURE.to_vec(),
            no_ihdr,
            huge,
        ] {
            assert_eq!(strip_metadata(&bad), None);
        }
    }

    #[test]
    fn publish_sends_only_the_stripped_picture_without_identifying_headers() {
        let shot = Screenshot {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let (endpoint, server) = serve(
            "201 Created",
            r#"{"url":"https://shots.example/abcdefghijklmnopqrstuv","expires_in":86400}"#.into(),
        );
        let link = publish(&endpoint, &shot).unwrap();
        assert_eq!(link, "https://shots.example/abcdefghijklmnopqrstuv");
        let request = server.join().unwrap();
        let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
        let mut names: Vec<&str> = head
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':').map(|(name, _)| name))
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["accept", "content-length", "content-type", "host"]);
        let body = &request[end + 4..];
        assert_eq!(chunk_kinds(body), [*b"IHDR", *b"IDAT", *b"IEND"]);
        assert_eq!(body, test_png().as_slice());
    }

    fn accept_now(listener: &TcpListener) -> Option<TcpStream> {
        match listener.accept() {
            Ok((stream, _)) => Some(stream),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
            Err(error) => panic!("accept failed: {error}"),
        }
    }

    #[test]
    fn the_panel_sends_nothing_until_publish_is_clicked() {
        use std::path::PathBuf;
        use std::time::Instant;

        use crate::image_clipboard::ImageClipboard;
        use crate::screenshot_panel::{Outcome, ScreenshotPanel, layout};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        let mut panel = ScreenshotPanel::new(
            ImageClipboard::new(Box::new(|_| Ok(()))),
            |_| Ok(()),
            publisher(Some(&endpoint)),
        );
        let size = (427.0, 240.0);
        let now = Instant::now();
        panel.begin(
            Screenshot {
                width: 2,
                height: 1,
                rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
            },
            |_| Ok(PathBuf::from("/shots/a.png")),
            now,
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.update(now, Some(size)).is_none() {
            assert!(Instant::now() < deadline, "the save never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        let l = layout(size);
        for rect in [l.copy, l.open, l.panel] {
            panel.set_cursor(rect.x + 1.0, rect.y + 1.0);
            panel.click(size, now);
            panel.update(now, Some(size));
        }
        std::thread::sleep(Duration::from_millis(200));
        panel.update(now, Some(size));
        assert!(accept_now(&listener).is_none(), "something was sent");

        panel.set_cursor(l.publish.x + 1.0, l.publish.y + 1.0);
        assert!(panel.click(size, now));
        let mut stream = loop {
            if let Some(stream) = accept_now(&listener) {
                break stream;
            }
            assert!(Instant::now() < deadline, "publish sent nothing");
            std::thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false).unwrap();
        let request = read_request(&mut stream);
        assert!(request.starts_with(b"POST /upload HTTP/1.1"));
        let body = r#"{"url":"https://shots.example/abcdefghijklmnopqrstuv"}"#;
        let reply = format!(
            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).unwrap();
        drop(stream);
        let outcome = loop {
            if let Some(outcome) = panel.update(now, Some(size)) {
                break outcome;
            }
            assert!(Instant::now() < deadline, "no link arrived");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(
            outcome,
            Outcome::Published("https://shots.example/abcdefghijklmnopqrstuv".into())
        );
        assert!(accept_now(&listener).is_none());
    }
}
