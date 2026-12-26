use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

const ANSWER: &str =
    "HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-type: application/json\r\n\r\n{}";
const CODE_OF_A_REMOVAL: u8 = 77;
const MISSING: &str = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";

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
    let home = PathBuf::from(std::env::var_os("T3CODE_HOME").expect("T3CODE_HOME"));
    let version = program.ancestors().nth(2).and_then(Path::file_name);
    let mut database = File::options()
        .create(true)
        .append(true)
        .open(home.join("userdata/state.sqlite"))
        .expect("database");
    writeln!(database, "{}", version.expect("version").display()).expect("note");
}

fn answer(mut stream: TcpStream) -> std::io::Result<()> {
    let mut request = String::new();
    BufReader::new(&stream).read_line(&mut request)?;
    let answer = match request.split_whitespace().nth(1) {
        Some("/agent") => {
            start_agent();
            ANSWER
        }
        Some("/.well-known/t3/environment") => ANSWER,
        _ => MISSING,
    };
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
