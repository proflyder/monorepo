use std::fs::Permissions;
use std::io::{BufRead as _, BufReader};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::Server;
use crate::keys::PrivateKey;
use crate::restore::unpack;
use crate::run::{Backup, Outcome};
use crate::testing::Mac;

const RECEIVER: &str = include_str!("../../../../backup/t3/receive.py");
const SPARE: &str = "SPARE_BYTES = 10 * 1024**3";
const SSHD: &str = "/usr/sbin/sshd";

struct Daemon {
    child: Child,
    port: u16,
    host_key: String,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.child.kill().expect("kill");
        self.child.wait().expect("ended");
    }
}

fn account() -> String {
    let output = Command::new("/usr/bin/id").arg("-un").output().expect("id");
    String::from_utf8(output.stdout)
        .expect("text")
        .trim()
        .to_owned()
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).expect("time");
    since.as_secs().cast_signed()
}

impl Daemon {
    fn start(mac: &Mac, sender: &str) -> Self {
        assert!(RECEIVER.contains(SPARE));
        mac.write(
            "server/receive.py",
            RECEIVER.replace(SPARE, "SPARE_BYTES = 0"),
        );
        mac.write("server/copies/.keep", "");
        let folder = mac.path("server").canonicalize().expect("server");
        let place = folder.display();
        mac.write(
            "server/authorized_keys",
            format!(
                "restrict,command=\"/usr/bin/python3 -I {place}/receive.py {place}/copies\" {sender}\n"
            ),
        );
        let key = folder.join("host_key");
        let made = Command::new("/usr/bin/ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status();
        assert!(made.expect("ssh-keygen").success());
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
        let port = free.local_addr().expect("address").port();
        drop(free);
        mac.write(
            "server/sshd_config",
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {place}/host_key\nPidFile none\n\
                 AuthorizedKeysFile {place}/authorized_keys\nStrictModes no\nUsePAM no\n\
                 PasswordAuthentication no\nKbdInteractiveAuthentication no\n"
            ),
        );
        std::fs::set_permissions(&key, Permissions::from_mode(0o600)).expect("mode");
        let mut child = Command::new(SSHD)
            .args(["-D", "-e", "-f"])
            .arg(folder.join("sshd_config"))
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("sshd");
        let mut log = BufReader::new(child.stderr.take().expect("log")).lines();
        let listens = log.any(|line| line.expect("line").contains("listening"));
        assert!(listens, "sshd does not listen");
        std::thread::spawn(move || log.for_each(drop));
        let host_key = std::fs::read_to_string(key.with_extension("pub")).expect("host key");
        Self {
            child,
            port,
            host_key,
        }
    }

    fn server(&self, host_key: &str) -> Server {
        let address = format!("{}@127.0.0.1:{}", account(), self.port);
        Server::new(&address, host_key).expect("server")
    }
}

fn backup(mac: &Mac, key: &PrivateKey) -> (Backup, String) {
    let backup = mac.backup();
    let sender = backup.init(&key.public()).expect("init");
    backup.add_project(&mac.path("app")).expect("project");
    (backup, sender)
}

#[test]
fn a_copy_travels_through_ssh_and_the_receiver_and_comes_back() {
    let mac = Mac::new();
    mac.project("app");
    mac.thread("app", "t1", "First", &[("claudeAgent", "aa-1")]);
    let noise: String = (0..400_000_u64)
        .map(|index| format!("{:016x}\n", index.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
        .collect();
    mac.write("claude/projects/-app/aa-1.jsonl", &noise);
    let key = PrivateKey::generate();
    let (backup, sender) = backup(&mac, &key);
    let daemon = Daemon::start(&mac, &sender);

    let foreign =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    backup.set_server(daemon.server(foreign)).expect("server");
    let error = backup.now(now()).expect_err("another host key");
    assert!(error.to_string().contains("ssh failed"), "{error:#}");
    assert!(!mac.path("server/copies/new.age").exists());

    let server = daemon.server(&daemon.host_key);
    backup.set_server(server).expect("server");
    assert!(matches!(backup.now(now()), Ok(Outcome::Sent(_))));
    let target = mac.path("restored");
    unpack(&mac.path("server/copies/new.age"), &key, &target).expect("restore");
    let session = std::fs::read_to_string(target.join("claude/projects/-app/aa-1.jsonl"));
    assert!(session.expect("session") == noise);

    std::fs::remove_file(mac.path("backup/state.json")).expect("forget");
    let error = backup.now(now()).expect_err("a second copy on one day");
    assert!(error.to_string().contains("did not send"), "{error:#}");
}

#[test]
fn an_unreachable_server_is_told_and_remembered() {
    let mac = Mac::new();
    mac.project("app");
    mac.thread("app", "t1", "First", &[]);
    let (backup, _) = backup(&mac, &PrivateKey::generate());
    let server = Server::new("127.0.0.1:9", "ssh-ed25519 AAAA").expect("server");
    backup.set_server(server).expect("server");
    assert!(backup.now(now()).is_err());
    let complaints = backup.state().expect("state").complaints(now());
    assert!(complaints[0].contains("refused"), "{complaints:?}");
}
