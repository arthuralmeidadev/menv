//! `menv serve` static file server for the generated build output.
//!
//! The boot screen and every built artifact are plain files, so a small
//! read-only HTTP server is enough. Responses use `Cache-Control: no-store` so
//! rebuilding while the server is running always shows the new manifest and
//! modules without a hard refresh.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio, exit},
    thread,
    time::Duration,
};

use crate::{cli::ServeArgs, dispatcher::build::util};

const MAX_HEADER_BYTES: usize = 64 * 1024;

pub fn serve(args: ServeArgs) {
    if let Err(error) = run_server(args) {
        eprintln!("Error: {error}");
        exit(1);
    }
}

fn run_server(args: ServeArgs) -> Result<(), String> {
    let output_dir = util::resolve_against_repo(&args.input_dir, &args.output_dir);
    if !output_dir.is_dir() {
        return Err(format!(
            "build output '{}' was not found; run `menv build` first",
            output_dir.display()
        ));
    }

    let root = fs::canonicalize(&output_dir)
        .map_err(|err| format!("failed to resolve '{}': {err}", output_dir.display()))?;

    if !root.join("index.html").is_file() {
        eprintln!(
            "Warning: '{}' has no index.html; the root URL will return 404 until a build writes one.",
            output_dir.display()
        );
    }

    let listener = TcpListener::bind((args.host.as_str(), args.port))
        .map_err(|err| format!("failed to listen on {}:{}: {err}", args.host, args.port))?;
    let port = listener
        .local_addr()
        .map(|address| address.port())
        .unwrap_or(args.port);
    let url = browser_url(&args.host, port);

    println!("Serving '{}' at {url}", output_dir.display());
    println!("Press Ctrl+C to stop.");

    if !args.no_open {
        open_browser(&url);
    }

    // Each connection gets its own thread so a slow browser connection cannot
    // block module or asset requests. The server intentionally runs until the
    // process is interrupted.
    thread::scope(|scope| {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let root = &root;
                    scope.spawn(move || {
                        let _ = handle_connection(stream, root);
                    });
                }
                Err(error) => eprintln!("Warning: failed to accept connection: {error}"),
            }
        }
    });

    Ok(())
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));

    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|err| format!("failed to clone connection: {err}"))?,
    );

    let mut request_line = String::new();
    reader
        .read_line(&mut request_line)
        .map_err(|err| format!("failed to read request: {err}"))?;

    if request_line.trim().is_empty() {
        return Ok(());
    }

    let mut header_bytes = request_line.len();
    loop {
        let mut header_line = String::new();
        let read = reader
            .read_line(&mut header_line)
            .map_err(|err| format!("failed to read request headers: {err}"))?;

        if read == 0 || header_line == "\r\n" || header_line == "\n" {
            break;
        }

        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return write_text_response(
                &mut stream,
                "431 Request Header Fields Too Large",
                "request headers are too large",
                false,
                &[],
            );
        }
    }

    let mut request_parts = request_line.split_whitespace();
    let method = request_parts.next().unwrap_or_default();
    let target = request_parts.next().unwrap_or_default();
    let is_head = method == "HEAD";

    if method != "GET" && method != "HEAD" {
        return write_text_response(
            &mut stream,
            "405 Method Not Allowed",
            "only GET and HEAD are supported",
            is_head,
            &[("Allow", "GET, HEAD")],
        );
    }

    let url_path = target.split(['?', '#']).next().unwrap_or(target);

    if !url_path.starts_with('/') {
        return write_text_response(
            &mut stream,
            "400 Bad Request",
            "invalid request target",
            is_head,
            &[],
        );
    }

    match resolve_requested_file(root, url_path) {
        Ok(Some(file)) => serve_file(&mut stream, &file, is_head),
        Ok(None) => {
            write_text_response(&mut stream, "404 Not Found", "file not found", is_head, &[])
        }
        Err(message) => write_text_response(&mut stream, "400 Bad Request", message, is_head, &[]),
    }
}

/// Resolve a URL path to a file under `root`, refusing traversal and symlinks
/// that escape the output directory. `Ok(None)` means the file does not exist.
fn resolve_requested_file(root: &Path, url_path: &str) -> Result<Option<PathBuf>, &'static str> {
    let decoded = decode_url_path(url_path)?;

    // Backslashes are path separators on Windows; reject them so an encoded
    // `%5C..%5C` cannot bypass the `..` segment check below.
    if decoded.contains('\0') || decoded.contains('\\') {
        return Ok(None);
    }

    let mut target = root.to_path_buf();
    for segment in decoded.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Ok(None);
        }
        target.push(segment);
    }

    let Ok(canonical) = fs::canonicalize(&target) else {
        return Ok(None);
    };

    // Canonicalizing resolves symlinks, so this also rejects links pointing
    // outside the output directory.
    if !canonical.starts_with(root) {
        return Ok(None);
    }

    if canonical.is_dir() {
        let index = canonical.join("index.html");
        return Ok(fs::canonicalize(&index)
            .ok()
            .filter(|path| path.starts_with(root) && path.is_file()));
    }

    Ok(canonical.is_file().then_some(canonical))
}

fn decode_url_path(raw: &str) -> Result<String, &'static str> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err("invalid percent-encoding");
            }

            let high = decode_hex_digit(bytes[index + 1]).ok_or("invalid percent-encoding")?;
            let low = decode_hex_digit(bytes[index + 2]).ok_or("invalid percent-encoding")?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8(decoded).map_err(|_| "request path is not valid UTF-8")
}

fn decode_hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn serve_file(stream: &mut TcpStream, path: &Path, is_head: bool) -> Result<(), String> {
    match fs::read(path) {
        Ok(body) => write_http_response(
            stream,
            "200 OK",
            content_type_for(path),
            &body,
            is_head,
            &[],
        ),
        Err(error) => write_text_response(
            stream,
            "500 Internal Server Error",
            &format!("failed to read file: {error}"),
            is_head,
            &[],
        ),
    }
}

fn write_text_response(
    stream: &mut TcpStream,
    status: &str,
    message: &str,
    is_head: bool,
    extra_headers: &[(&str, &str)],
) -> Result<(), String> {
    write_http_response(
        stream,
        status,
        "text/plain; charset=utf-8",
        message.as_bytes(),
        is_head,
        extra_headers,
    )
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    is_head: bool,
    extra_headers: &[(&str, &str)],
) -> Result<(), String> {
    let mut headers = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n",
        body.len()
    );

    for (name, value) in extra_headers {
        headers.push_str(name);
        headers.push_str(": ");
        headers.push_str(value);
        headers.push_str("\r\n");
    }
    headers.push_str("\r\n");

    stream
        .write_all(headers.as_bytes())
        .map_err(|err| format!("failed to write response headers: {err}"))?;

    if !is_head {
        stream
            .write_all(body)
            .map_err(|err| format!("failed to write response body: {err}"))?;
    }

    stream
        .flush()
        .map_err(|err| format!("failed to flush response: {err}"))
}

fn content_type_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn browser_url(host: &str, port: u16) -> String {
    let host = match host {
        "0.0.0.0" | "::" => "127.0.0.1",
        other => other,
    };

    if host.contains(':') {
        format!("http://[{host}]:{port}/")
    } else {
        format!("http://{host}:{port}/")
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };

    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Err(error) = command.spawn() {
        eprintln!("Warning: could not open the browser automatically: {error}");
    }
}
