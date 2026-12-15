//! The QEMU guest agent, through libvirt: just enough to run a program and
//! learn that it ended.

use std::fmt::Write;

use derisk_libvirt::{Connection, Domain, code};

use super::error::{Error, Result};

/// How long libvirt waits for one answer from the agent, in seconds.
const ANSWER_SECONDS: i32 = 5;

/// How a program the agent ran ended.
#[derive(Debug, Eq, PartialEq)]
pub enum Ended {
    /// It exited with this code.
    Code(i64),
    /// A signal killed it.
    Signal(i64),
}

/// The agent of one running machine.
pub struct Agent<'a> {
    /// The connection the machine was started on.
    pub connection: &'a Connection,
    /// The machine.
    pub domain: &'a Domain,
}

impl Agent<'_> {
    /// Whether the agent answers yet; it comes up some way into the boot.
    pub fn ready(&self) -> Result<bool> {
        match self.ask(r#"{"execute":"guest-ping"}"#) {
            Ok(_) => Ok(true),
            Err(Error::Libvirt(e))
                if matches!(
                    e.code(),
                    Some(code::AGENT_UNRESPONSIVE | code::OPERATION_INVALID)
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Starts `path` with `args` as root and returns its process ID in the
    /// guest, without waiting for it.
    pub fn start(&self, path: &str, args: &[&str]) -> Result<u64> {
        let args: Vec<String> = args.iter().map(|a| Agent::quoted(a)).collect();
        let command = format!(
            r#"{{"execute":"guest-exec","arguments":{{"path":{},"arg":[{}],"capture-output":false}}}}"#,
            Agent::quoted(path),
            args.join(",")
        );
        let reply = self.ask(&command)?;
        Agent::number(&reply, "pid")
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| Error::Agent(format!("no process ID in {reply}")))
    }

    /// How the program started as `pid` ended, or `None` while it runs.
    pub fn ended(&self, pid: u64) -> Result<Option<Ended>> {
        let reply = self.ask(&format!(
            r#"{{"execute":"guest-exec-status","arguments":{{"pid":{pid}}}}}"#
        ))?;
        if !reply.contains(r#""exited":true"#) {
            return Ok(None);
        }
        Ok(Some(
            match (
                Agent::number(&reply, "exitcode"),
                Agent::number(&reply, "signal"),
            ) {
                (Some(code), _) => Ended::Code(code),
                (None, Some(signal)) => Ended::Signal(signal),
                (None, None) => return Err(Error::Agent(format!("no exit status in {reply}"))),
            },
        ))
    }

    fn ask(&self, command: &str) -> Result<String> {
        let reply = self
            .connection
            .qemu_agent_command(self.domain, command, ANSWER_SECONDS)?
            .unwrap_or_default();
        if reply.contains(r#""error""#) {
            return Err(Error::Agent(reply));
        }
        Ok(reply)
    }

    /// A string as JSON spells one.
    fn quoted(text: &str) -> String {
        let mut out = String::from('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => {
                    write!(out, "\\u{:04x}", u32::from(c)).ok();
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// The whole number after `"key":` in what the agent answered, which
    /// has a fixed shape (`{"return":{"pid":12}}`).
    fn number(reply: &str, key: &str) -> Option<i64> {
        let rest = reply.split_once(&format!("\"{key}\":"))?.1.trim_start();
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '-'))
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_read_and_strings_quoted() {
        assert_eq!(Agent::number(r#"{"return":{"pid":812}}"#, "pid"), Some(812));
        assert_eq!(
            Agent::number(r#"{"return":{"exited":true,"exitcode":-2}}"#, "exitcode"),
            Some(-2)
        );
        assert_eq!(Agent::number(r#"{"return":{}}"#, "pid"), None);
        assert_eq!(Agent::quoted("a\"b\\c\n"), r#""a\"b\\c\u000a""#);
    }
}
