mod api;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

const CODE_OF_A_REMOVAL: u8 = 77;
const MISSING: &str = "HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";

fn agent() -> ! {
    #[cfg(unix)]
    rustix::process::setsid().expect("own session");
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn start_agent() {
    let path = std::env::var_os("PATH").expect("PATH");
    let program = std::env::split_paths(&path)
        .map(|folder| folder.join(format!("claude{}", std::env::consts::EXE_SUFFIX)))
        .find(|program| program.exists());
    let mut child = Command::new(program.expect("claude"))
        .stdin(Stdio::null())
        .spawn()
        .expect("agent");
    std::thread::spawn(move || child.wait());
}

fn note_start(program: &Path) {
    let version = program.ancestors().nth(2).and_then(Path::file_name);
    let mut database = File::options()
        .create(true)
        .append(true)
        .open(api::data().join("state.sqlite"))
        .expect("database");
    writeln!(database, "{}", version.expect("version").display()).expect("note");
}

fn request(stream: &TcpStream) -> std::io::Result<(String, String)> {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let line = line.trim_end().to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().expect("length");
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let path = first.split_whitespace().nth(1).unwrap_or_default();
    Ok((path.to_owned(), String::from_utf8_lossy(&body).into_owned()))
}

fn answer(mut stream: TcpStream) -> std::io::Result<()> {
    let (path, body) = request(&stream)?;
    let answer = match path.as_str() {
        "/agent" => {
            start_agent();
            Some("{}".to_owned())
        }
        "/variables" => {
            let variables: std::collections::BTreeMap<_, _> = std::env::vars().collect();
            Some(format!("{variables:?} {:?}", std::env::current_dir()?))
        }
        "/.well-known/t3/environment" => Some("{}".to_owned()),
        path => {
            let port = stream.local_addr()?.port();
            api::answer(path, port, &body).map(|answer| answer.to_string())
        }
    };
    let answer = answer.map_or_else(
        || MISSING.to_owned(),
        |body| {
            format!(
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\
                 content-type: application/json\r\n\r\n{body}",
                body.len()
            )
        },
    );
    stream.write_all(answer.as_bytes())
}

fn serve(program: &Path, arguments: &[String]) -> ExitCode {
    if program.with_file_name("broken").exists() {
        eprintln!("this version is broken");
        return ExitCode::FAILURE;
    }
    let value = |name: &str| {
        let mut rest = arguments.iter().skip_while(|argument| *argument != name);
        rest.nth(1).expect("value").as_str()
    };
    assert_eq!(value("--host"), "127.0.0.1");
    let port: u16 = value("--port").parse().expect("port");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("listen");
    note_start(program);
    for stream in listener.incoming().flatten() {
        if let Err(error) = answer(stream) {
            eprintln!("{error}");
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    if Path::new(&arguments[0])
        .file_stem()
        .is_some_and(|name| name == "claude")
    {
        if arguments.len() > 1 {
            println!("1.0.0 (fake)");
            return ExitCode::SUCCESS;
        }
        agent();
    }
    if Path::new(&arguments[0])
        .file_stem()
        .is_some_and(|name| name == "owner-node")
    {
        return ExitCode::from(CODE_OF_A_REMOVAL);
    }
    let program = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .expect("program");
    match arguments.get(1).map(String::as_str) {
        Some("serve") => serve(&program, &arguments),
        Some("setup") => {
            println!("asked for {}", arguments[1..].join(" "));
            ExitCode::SUCCESS
        }
        Some("auth") => {
            println!("{{\"credential\":\"fake-code\"}}");
            ExitCode::SUCCESS
        }
        _ => ExitCode::FAILURE,
    }
}
