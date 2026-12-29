use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::{embed::Model, extract};

const REPLY_MARK: u8 = 1;

pub struct Reply {
    pub header: Value,
    pub body: Vec<u8>,
}

struct Process {
    child: Child,
    input: ChildStdin,
    replies: Receiver<Reply>,
}

pub struct Worker {
    data: PathBuf,
    process: Option<Process>,
    last_used: Instant,
}

impl Worker {
    pub fn new(data: &Path) -> Self {
        Self {
            data: data.to_path_buf(),
            process: None,
            last_used: Instant::now(),
        }
    }

    pub fn call(&mut self, mut header: Value, body: &[u8], timeout: Duration) -> Result<Reply> {
        header["body"] = body.len().into();
        let reply = self.exchange(&header, body, timeout);
        self.last_used = Instant::now();
        match reply {
            Ok(reply) => match reply.header["error"].as_str() {
                Some(message) => Err(anyhow!(message.to_owned())),
                None => Ok(reply),
            },
            Err(error) => {
                self.stop();
                Err(error)
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.child.kill();
            let _ = process.child.wait();
        }
    }

    pub fn stop_if_idle(&mut self, idle: Duration) {
        if self.last_used.elapsed() > idle {
            self.stop();
        }
    }

    pub fn running(&self) -> bool {
        self.process.is_some()
    }

    fn exchange(&mut self, header: &Value, body: &[u8], timeout: Duration) -> Result<Reply> {
        if self.process.is_none() {
            self.process = Some(start(&self.data)?);
        }
        let process = self.process.as_mut().context("worker is not running")?;
        writeln!(process.input, "{header}")?;
        process.input.write_all(body)?;
        process.input.flush()?;
        process
            .replies
            .recv_timeout(timeout)
            .context("the worker stopped or took too long")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn start(data: &Path) -> Result<Process> {
    let program = std::env::current_exe()?;
    let mut command = low_priority(&program);
    command.arg("worker").arg(data);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start the worker")?;
    let input = child.stdin.take().context("worker has no input")?;
    let output = child.stdout.take().context("worker has no output")?;
    let (sender, replies) = channel();
    thread::spawn(move || {
        let mut output = BufReader::new(output);
        while let Ok(reply) = read_reply(&mut output) {
            if sender.send(reply).is_err() {
                break;
            }
        }
    });
    Ok(Process {
        child,
        input,
        replies,
    })
}

#[cfg(windows)]
fn low_priority(program: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    command
}

#[cfg(not(windows))]
fn low_priority(program: &Path) -> Command {
    let mut command = Command::new("nice");
    command.args(["-n", "10"]).arg(program);
    command
}

fn read_reply(output: &mut impl BufRead) -> Result<Reply> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if output.read_until(b'\n', &mut line)? == 0 {
            bail!("worker closed its output");
        }
        if line.first() == Some(&REPLY_MARK) {
            break;
        }
    }
    let header: Value = serde_json::from_slice(&line[1..])?;
    let mut body = vec![0; header["body"].as_u64().unwrap_or(0) as usize];
    output.read_exact(&mut body)?;
    Ok(Reply { header, body })
}

pub fn serve(data: &Path) -> Result<()> {
    let mut input = BufReader::new(std::io::stdin());
    let mut output = std::io::stdout();
    let mut model = None;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let request: Value = serde_json::from_str(&line)?;
        let mut body = vec![0; request["body"].as_u64().unwrap_or(0) as usize];
        input.read_exact(&mut body)?;
        let (mut header, body) = answer(data, &mut model, &request, &body)
            .unwrap_or_else(|error| (json!({"error": format!("{error:#}")}), Vec::new()));
        header["body"] = body.len().into();
        write!(output, "\n{}{header}\n", char::from(REPLY_MARK))?;
        output.write_all(&body)?;
        output.flush()?;
    }
}

fn answer(
    data: &Path,
    model: &mut Option<Model>,
    request: &Value,
    body: &[u8],
) -> Result<(Value, Vec<u8>)> {
    let field = |name: &str| request[name].as_str().unwrap_or_default();
    if field("op") == "extract" {
        let extracted = extract::extract(data, field("kind"), field("location"))?;
        return extract::pack(extracted);
    }
    if model.is_none() {
        *model = Some(Model::load(data)?);
    }
    let model = model.as_mut().context("the model is not loaded")?;
    let vector = match field("op") {
        "query" => model.query(field("text"))?,
        "document" => model.document(field("title"), field("text"))?,
        "image" => model.image(body)?,
        other => bail!("unknown request {other}"),
    };
    Ok((json!({}), vector))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_survive_stray_output() {
        let mut stream = b"warning: noisy library\nhalf a line".to_vec();
        stream.extend(b"\n\x01{\"body\":3}\nabc");
        stream.extend(b"\n\x01{\"body\":0,\"ok\":true}\n");
        let mut stream = stream.as_slice();
        assert_eq!(read_reply(&mut stream).unwrap().body, b"abc");
        assert_eq!(read_reply(&mut stream).unwrap().header["ok"], true);
        assert!(read_reply(&mut stream).is_err());
    }
}
