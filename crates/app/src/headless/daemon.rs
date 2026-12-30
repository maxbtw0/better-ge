//! One named loopback endpoint per user and session. The token stays in the user profile.
use super::{tools, Result, Session};
use crate::mcp;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

fn directory(name: &str) -> Result<PathBuf> {
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err("Session names accept 1..64 ASCII letters, digits, - and _".into());
    }
    let base = dirs::data_local_dir().ok_or("Missing user data directory")?;
    Ok(base.join("betterGE").join("headless").join(format!("session-{name}")))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Address {
    port: u16,
    token: String,
}

pub fn serve(name: &str, mut session: Session) -> Result<()> {
    let dir = directory(name)?;
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("server.lock"))?;
    lock.try_lock().map_err(|_| format!("Session {name} is already running"))?;
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| e.to_string())?;
    let endpoint = Address {
        port: socket.local_addr()?.port(),
        token: key.iter().map(|b| format!("{b:02x}")).collect(),
    };
    let file = dir.join("endpoint.json");
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&mut tmp, &endpoint)?;
    tmp.persist(&file)?;
    let mut running = true;
    let pid = std::process::id();
    println!(
        "{}",
        json!({"session":name,"pid":pid,"root":session.root,"write":session.write,"python":session.python})
    );
    std::io::stdout().flush()?;
    while running {
        let (stream, _) = socket.accept()?;
        mcp::exchange(stream, &endpoint.token, |method, mut args| {
            if method == "_stop" {
                if args["discard"] != true && session.docs.values().any(|d| d.unexported()) {
                    return Err("Unexported changes. Export them first or use stop --discard".into());
                }
                running = false;
                return Ok(json!({"stopped":name}));
            }
            if method == "_info" {
                return Ok(json!({"pid":pid,"session":name,"write":session.write,"python":session.python}));
            }
            if !args.is_object() {
                return Err("Expected tool arguments".into());
            }
            if args.get("document").is_none() && session.docs.len() == 1 {
                args["document"] = json!(session.docs.keys().next());
            }
            if method == "_render" {
                return session.render_batch(&args, true).map_err(|e| e.to_string());
            }
            session.call(&method, &args).map_err(|e| e.to_string())
        });
    }
    std::fs::remove_file(file)?;
    Ok(())
}

pub fn start(name: &str, session: &Session) -> Result<()> {
    use std::process::{Command, Stdio};
    directory(name)?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["--headless", "serve", "--session", name, "--root"])
        .arg(&session.root);
    if session.write {
        cmd.arg("--write");
    }
    if session.python {
        cmd.arg("--python");
    }
    #[cfg(windows)]
    {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
        // Windows also passes inheritable handles unrelated to the three redirected
        // streams. Keeping the caller's pipes open makes subprocess.run wait forever.
        for handle in [
            std::io::stdin().as_raw_handle(),
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ] {
            if !handle.is_null() {
                // SAFETY: borrowed process handles. Only the inherit bit is cleared.
                unsafe {
                    SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut ready = String::new();
    if BufReader::new(child.stdout.take().unwrap()).read_line(&mut ready)? == 0 {
        let out = child.wait_with_output()?;
        return Err(format!("Server startup failed: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    print!("{ready}");
    Ok(())
}

pub struct Client {
    endpoint: Address,
}
impl Client {
    pub fn connect(name: &str) -> Result<Self> {
        let file = directory(name)?.join("endpoint.json");
        let bytes = std::fs::read(file)
            .map_err(|_| format!("No session {name}. Start with --headless start --session {name} --root DIRECTORY"))?;
        Ok(Self {
            endpoint: serde_json::from_slice(&bytes)?,
        })
    }

    pub fn call(&self, method: &str, args: &Value) -> Result<Value> {
        let e = &self.endpoint;
        let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, e.port).into(), Duration::from_secs(3))?;
        stream.set_read_timeout(Some(Duration::from_secs(mcp::MAX_TIMEOUT + 60)))?;
        let req = json!({"token":e.token,"method":method,"params":args});
        let bytes = serde_json::to_vec(&req)?;
        if bytes.len() >= 4 << 20 {
            return Err("Request too large".into());
        }
        stream.write_all(&bytes)?;
        stream.write_all(b"\n")?;
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response)?;
        let mut answer: Value = serde_json::from_str(&response)?;
        if let Some(ok) = answer.get_mut("ok") {
            return Ok(ok.take());
        }
        Err(answer["error"]
            .as_str()
            .unwrap_or("Invalid server response")
            .to_string()
            .into())
    }

    pub fn proxy(&self) -> Result<()> {
        let info = self.call("_info", &json!({}))?;
        let mut stdout = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Some(answer) = mcp::stdio::dispatch(
                &line,
                "better-ge-headless",
                tools::INSTRUCTIONS,
                || tools::list(info["write"] == true, info["python"] == true, true),
                |method, args| self.call(method, args).map_err(|e| e.to_string()),
            ) {
                writeln!(stdout, "{answer}")?;
                stdout.flush()?;
            }
        }
        Ok(())
    }
}
