//! `menv serve` static file server for the generated build output.
//!
//! The boot screen and every built artifact are plain files, so a small
//! read-only HTTP server is enough. Responses use `Cache-Control: no-store` so
//! rebuilding while the server is running always shows the new manifest and
//! modules without a hard refresh.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio, exit},
    thread,
};

use tiny_http::{Header, Method, Request, Response, Server};

use crate::{
    cli::{BuildArgs, ServeArgs},
    dispatcher::{build, build::util},
    ui::Ui,
};

pub fn serve(args: ServeArgs) {
    if let Err(error) = run_server(args) {
        eprintln!("Error: {error}");
        exit(1);
    }
}

fn run_server(args: ServeArgs) -> Result<(), String> {
    let output_dir = util::resolve_against_repo(&args.input_dir, &args.output_dir);

    if !output_dir.join("manifest.json").is_file() {
        println!(
            "menv {} - serve previews over HTTP",
            env!("CARGO_PKG_VERSION")
        );
        if output_dir.exists() {
            println!(
                "No manifest.json found in '{}'; running build automatically...",
                output_dir.display()
            );
        } else {
            println!(
                "Build output '{}' was not found; running build automatically...",
                output_dir.display()
            );
        }
        println!();

        build::run_build(BuildArgs {
            config: args.config.clone(),
            input_dir: args.input_dir.clone(),
            output_dir: args.output_dir.clone(),
        })
        .map_err(|error| format!("automatic build failed: {error}"))?;
        println!();
    }

    let ui = Ui::spinner();
    ui.set_message(format!("Preparing server for '{}'", output_dir.display()));

    if !output_dir.is_dir() {
        return Err(format!(
            "build output '{}' was not found; run `menv build` first",
            output_dir.display()
        ));
    }

    let root = fs::canonicalize(&output_dir)
        .map_err(|err| format!("failed to resolve '{}': {err}", output_dir.display()))?;

    if !root.join("index.html").is_file() {
        ui.eprintln(format!(
            "Warning: '{}' has no index.html; the root URL will return 404 until a build writes one.",
            output_dir.display()
        ));
    }

    let server = Server::http((args.host.as_str(), args.port))
        .map_err(|err| format!("failed to listen on {}:{}: {err}", args.host, args.port))?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|address| address.port())
        .unwrap_or(args.port);
    let url = browser_url(&args.host, port);

    ui.finish_and_clear();
    drop(ui);

    println!("Serving '{}' at {url}", output_dir.display());
    if args.auto_open {
        println!("Opening {url} in your default browser...");
    } else {
        println!(
            "Open {url} in your browser (automatic browser launch is disabled by default; pass --auto-open to open it)."
        );
    }
    println!("Press Ctrl+C to stop.");

    if args.auto_open {
        open_browser(&url);
    }

    // Handle requests on separate threads so a slow response cannot block
    // other module or asset requests. The server intentionally runs until the
    // process is interrupted.
    thread::scope(|scope| {
        for request in server.incoming_requests() {
            let root = &root;
            scope.spawn(move || {
                if let Err(error) = handle_request(request, root) {
                    eprintln!("Warning: failed to send response: {error}");
                }
            });
        }
    });

    Ok(())
}

fn handle_request(request: Request, root: &Path) -> Result<(), String> {
    if !matches!(request.method(), Method::Get | Method::Head) {
        return request
            .respond(text_response(
                405,
                "only GET and HEAD are supported",
                &[("Allow", "GET, HEAD")],
            ))
            .map_err(|err| format!("failed to send response: {err}"));
    }

    let url_path = request
        .url()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned();

    if !url_path.starts_with('/') {
        return request
            .respond(text_response(400, "invalid request target", &[]))
            .map_err(|err| format!("failed to send response: {err}"));
    }

    let response = match resolve_requested_file(root, &url_path) {
        Ok(Some(file)) => file_response(&file),
        Ok(None) => text_response(404, "file not found", &[]),
        Err(message) => text_response(400, message, &[]),
    };

    request
        .respond(response)
        .map_err(|err| format!("failed to send response: {err}"))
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
        if segment.is_empty() {
            continue;
        }
        // Refuse `.`/`..` segments and hidden files such as `.meta.json`.
        if segment.starts_with('.') {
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

fn file_response(path: &Path) -> Response<std::io::Cursor<Vec<u8>>> {
    match fs::read(path) {
        // Reading the file even for HEAD lets `tiny_http` compute the
        // Content-Length header while suppressing the body itself.
        Ok(body) => base_response(body)
            .with_status_code(200)
            .with_header(header("Content-Type", &content_type_for(path))),
        Err(error) => text_response(500, &format!("failed to read file: {error}"), &[]),
    }
}

fn text_response(
    status: u16,
    message: &str,
    extra_headers: &[(&str, &str)],
) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut response = base_response(message.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"));

    for (name, value) in extra_headers {
        response = response.with_header(header(name, value));
    }

    response
}

fn base_response(body: Vec<u8>) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(body)
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes())
        .expect("static response header must be valid ASCII")
}

fn content_type_for(path: &Path) -> String {
    let guessed = mime_guess::from_path(path).first_or_octet_stream();
    let essence = match guessed.essence_str() {
        "application/javascript" | "application/x-javascript" => "text/javascript",
        other => other,
    };

    match essence {
        "text/html"
        | "text/css"
        | "text/plain"
        | "text/javascript"
        | "text/xml"
        | "application/json"
        | "application/xml"
        | "application/xhtml+xml" => {
            format!("{essence}; charset=utf-8")
        }
        other => other.to_owned(),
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
