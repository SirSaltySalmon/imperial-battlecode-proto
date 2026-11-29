//! The `ibc-coordinator` binary in its environment, started as a compose file or an env file starts it.

use ibc_coordinator::util::random_hex;
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

const ADMIN: &str = "admin-secret";

fn scratch(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ibc-ops-{tag}-{}", random_hex(6)))
}

/// A child process killed when dropped, so a failed assertion leaves no server behind.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// One HTTP/1.1 request (`"GET /path"`) to `addr`: the whole response, status line first.
fn http(addr: &str, request: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "{request} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

/// `${VAR:-}` in a compose file sets a variable to the empty string. The real binary, with every variable
/// its `--help` lists set that way, starts with each flag at its default: no distribution, and untrusted
/// workers register with the admin token.
#[test]
fn the_coordinator_starts_with_every_variable_set_empty() {
    let exe = env!("CARGO_BIN_EXE_ibc-coordinator");
    let help = Command::new(exe).arg("--help").output().unwrap().stdout;
    let help = String::from_utf8(help).unwrap();
    // Every IBC_ name in the text: `[env: IBC_NAME=value]`, `[env: IBC_NAME]` when values are hidden.
    let vars: BTreeSet<&str> = help
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| word.len() > 4 && word.starts_with("IBC_"))
        .collect();
    assert!(
        vars.contains("IBC_DISTRIBUTION") && vars.contains("IBC_TRUST_PROXY"),
        "{help}"
    );
    let data = scratch("empty-env");
    let mut cmd = Command::new(exe);
    for var in &vars {
        cmd.env(var, "");
    }
    cmd.env("IBC_DATA", &data)
        .env("IBC_ADMIN_TOKEN", ADMIN)
        .env("IBC_LISTEN", "127.0.0.1:0")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut server = Server(cmd.spawn().unwrap());
    let mut stderr = BufReader::new(server.0.stderr.take().unwrap());
    let mut log = String::new();
    let addr = loop {
        let mut line = String::new();
        assert!(stderr.read_line(&mut line).unwrap() > 0, "exited: {log}");
        log.push_str(&line);
        if let Some((_, rest)) = line.split_once("listening on http://") {
            break rest.split_whitespace().next().unwrap().to_string();
        }
    };
    let distribution = http(&addr, "GET /v1/distribution", "");
    assert!(distribution.starts_with("HTTP/1.1 404"), "{distribution}");
    assert!(
        distribution.contains("publishes no distribution"),
        "{distribution}"
    );
    let register = json!({"registration_token": ADMIN, "name": "w"}).to_string();
    let register = http(&addr, "POST /v1/workers/register", &register);
    assert!(register.starts_with("HTTP/1.1 200"), "{register}");
    drop(server);
    std::fs::remove_dir_all(&data).unwrap();
}
