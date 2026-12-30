//! The program window in an ordinary browser, only for development and interface checks.

use crate::Result;
use serde_json::{Value, json};
use shirma_core::desk::{self, Desk};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

pub fn run(ui: &str, port: &str) -> Result<()> {
    let var = |n: &str| std::env::var(n).map_err(|_| format!("{n} is not set"));
    let home = PathBuf::from(var("SHIRMA_HOME")?);
    let wake =
        desk::wake(var("SHIRMA_SERVER")?.into(), var("SHIRMA_MODEL")?.into(), std::env::var("SHIRMA_DEVICE").ok());
    let desk = Desk::new(&home, &[home.join("documents")], Path::new(&var("SHIRMA_PDFIUM")?), wake)?;
    let listener = TcpListener::bind(("127.0.0.1", port.parse()?))?;
    let host = listener.local_addr()?.to_string();
    let mut raw = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut raw)?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    println!("http://{host}/#{token}");
    std::thread::scope(|all| {
        for stream in listener.incoming().flatten() {
            // Each in its own thread: browsers open spare connections and keep them silent.
            all.spawn(|| answer(stream, &desk, Path::new(ui), &home, &host, &token));
        }
    });
    Ok(())
}

fn answer(mut stream: TcpStream, desk: &Desk, ui: &Path, home: &Path, host: &str, token: &str) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let (mut length, mut trusted, mut known) = (0usize, false, false);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.trim().split_once(": ") else { continue };
        match name.to_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap_or(0),
            "x-token" => known = value == token,
            "host" => trusted = value == host,
            // A foreign page in the same browser must not read documents.
            "origin" if value != format!("http://{host}") => return reply(&mut stream, 403, "text/plain", b""),
            _ => {}
        }
    }
    if !trusted {
        return reply(&mut stream, 403, "text/plain", b"");
    }
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
    if method == "GET" {
        let (file, kind) = match path {
            "/" => ("index.html", "text/html; charset=utf-8"),
            "/sheets.js" => ("sheets.js", "text/javascript; charset=utf-8"),
            "/app.js" => ("app.js", "text/javascript; charset=utf-8"),
            "/texts.js" => ("texts.js", "text/javascript; charset=utf-8"),
            "/style.css" => ("style.css", "text/css; charset=utf-8"),
            "/fonts/NotoSans-Regular.woff2" => ("fonts/NotoSans-Regular.woff2", "font/woff2"),
            "/fonts/NotoSans-SemiBold.woff2" => ("fonts/NotoSans-SemiBold.woff2", "font/woff2"),
            "/fonts/NotoSerif-Regular.woff2" => ("fonts/NotoSerif-Regular.woff2", "font/woff2"),
            _ => return reply(&mut stream, 404, "text/plain", b""),
        };
        return reply(&mut stream, 200, kind, &std::fs::read(ui.join(file))?);
    }
    // Nor may other programs on this computer.
    if !known {
        return reply(&mut stream, 403, "application/json", b"\"\"");
    }
    let mut body = vec![0; length.min(50_000_000)];
    reader.read_exact(&mut body)?;
    let args: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let result = match path {
        "/call" => desk.call(args["command"].as_str().unwrap_or(""), &args["args"]),
        "/version" => Ok(json!(env!("CARGO_PKG_VERSION"))),
        "/update_check" => Ok(Value::Null),
        // Instead of a file dialog: the path is in the file "pick".
        "/pick" => Ok(std::fs::read_to_string(home.join("pick")).map_or(Value::Null, |p| json!(p.trim()))),
        "/word_there" => Ok(json!("word")),
        "/reveal" | "/open_file" => Ok(Value::Null),
        _ => return reply(&mut stream, 404, "text/plain", b""),
    };
    let (status, value) = match result {
        Ok(v) => (200, v),
        Err(e) => (400, json!(e)),
    };
    reply(&mut stream, status, "application/json", value.to_string().as_bytes())
}

fn reply(stream: &mut TcpStream, status: u16, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
