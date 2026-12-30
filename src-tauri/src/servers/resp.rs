//! A small Redis client (RESP2 over TCP) for the Keys tab: Essenv talks to its Redis from Windows
//! on 127.0.0.1. Commands are sent as arrays of bulk strings (binary-safe, nothing is quoted or
//! interpolated), several at once when they do not depend on each other.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Simple(String),
    Error(String),
    Int(i64),
    Bulk(Vec<u8>),
    Array(Vec<Value>),
    Nil,
}

impl Value {
    /// Text of a simple or bulk string (lossy for binary data).
    pub fn text(&self) -> Option<String> {
        match self {
            Value::Simple(s) => Some(s.clone()),
            Value::Bulk(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            Value::Bulk(_) | Value::Simple(_) => self.text()?.parse().ok(),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Value::Array(a) => a,
            _ => &[],
        }
    }

    /// The value, or the error Redis answered.
    pub fn ok(self) -> Result<Value> {
        match self {
            Value::Error(e) => bail!("Redis: {e}"),
            v => Ok(v),
        }
    }
}

pub fn encode(args: &[&[u8]]) -> Vec<u8> {
    let mut out = format!("*{}\r\n", args.len()).into_bytes();
    for a in args {
        out.extend_from_slice(format!("${}\r\n", a.len()).as_bytes());
        out.extend_from_slice(a);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Bulk strings longer than this are cut (a huge value would fill the page).
const MAX_BULK: usize = 512 * 1024;

pub fn read_value(r: &mut impl BufRead) -> Result<Value> {
    let mut line = Vec::new();
    r.read_until(b'\n', &mut line)?;
    if line.len() < 3 || !line.ends_with(b"\r\n") {
        bail!("Redis closed the connection");
    }
    let body = String::from_utf8_lossy(&line[1..line.len() - 2]).into_owned();
    Ok(match line[0] {
        b'+' => Value::Simple(body),
        b'-' => Value::Error(body),
        b':' => Value::Int(body.parse().context("bad integer from Redis")?),
        b'$' => {
            let n: i64 = body.parse().context("bad length from Redis")?;
            if n < 0 {
                return Ok(Value::Nil);
            }
            let n = n as usize;
            let mut data = vec![0; n.min(MAX_BULK)];
            r.read_exact(&mut data)?;
            // Skip what is cut, then the CRLF.
            std::io::copy(&mut r.by_ref().take((n - data.len()) as u64 + 2), &mut std::io::sink())?;
            Value::Bulk(data)
        }
        b'*' => {
            let n: i64 = body.parse().context("bad length from Redis")?;
            if n < 0 {
                return Ok(Value::Nil);
            }
            let mut items = Vec::with_capacity(n.min(10_000) as usize);
            for _ in 0..n {
                items.push(read_value(r)?);
            }
            Value::Array(items)
        }
        c => bail!("unexpected reply from Redis ({:?})", c as char),
    })
}

pub struct Conn {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Conn {
    /// Connect to 127.0.0.1:port, log in when there is a password and select `db`.
    pub fn open(port: u16, password: Option<&str>, db: u32) -> Result<Conn> {
        let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(5)).with_context(|| format!("connecting to Redis on 127.0.0.1:{port}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_write_timeout(Some(Duration::from_secs(15)))?;
        let mut c = Conn { reader: BufReader::new(stream.try_clone()?), writer: stream };
        if let Some(p) = password {
            c.cmd(&["AUTH", p])?.ok()?;
        }
        if db != 0 {
            c.cmd(&["SELECT", &db.to_string()])?.ok()?;
        }
        Ok(c)
    }

    pub fn cmd(&mut self, args: &[&str]) -> Result<Value> {
        Ok(self.pipeline(&[args.iter().map(|a| a.as_bytes()).collect()])?.remove(0))
    }

    /// Send every command, then read every reply (in order).
    pub fn pipeline(&mut self, cmds: &[Vec<&[u8]>]) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for c in cmds {
            out.extend(encode(c));
        }
        self.writer.write_all(&out)?;
        cmds.iter().map(|_| read_value(&mut self.reader)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &[u8]) -> Value {
        read_value(&mut std::io::Cursor::new(s.to_vec())).unwrap()
    }

    #[test]
    fn commands_are_binary_safe_bulk_strings() {
        assert_eq!(encode(&[b"SET", b"a b", b"x\r\ny"]), b"*3\r\n$3\r\nSET\r\n$3\r\na b\r\n$4\r\nx\r\ny\r\n".to_vec());
    }

    #[test]
    fn replies_are_parsed() {
        assert_eq!(parse(b"+OK\r\n"), Value::Simple("OK".into()));
        assert_eq!(parse(b"-ERR nope\r\n"), Value::Error("ERR nope".into()));
        assert_eq!(parse(b":42\r\n").int(), Some(42));
        assert_eq!(parse(b"$-1\r\n"), Value::Nil);
        assert_eq!(parse(b"$5\r\nh\r\nlo\r\n").text().as_deref(), Some("h\r\nlo"));
        let a = parse(b"*3\r\n$1\r\na\r\n:1\r\n*1\r\n$0\r\n\r\n");
        assert_eq!(a.items().len(), 3);
        assert_eq!(a.items()[2].items()[0].text().as_deref(), Some(""));
        assert!(parse(b"-WRONGTYPE x\r\n").ok().is_err());
    }

    #[test]
    fn huge_values_are_cut_and_the_stream_stays_in_step() {
        let big = vec![b'x'; MAX_BULK + 10];
        let mut msg = format!("${}\r\n", big.len()).into_bytes();
        msg.extend(&big);
        msg.extend(b"\r\n+NEXT\r\n");
        let mut r = std::io::Cursor::new(msg);
        match read_value(&mut r).unwrap() {
            Value::Bulk(b) => assert_eq!(b.len(), MAX_BULK),
            v => panic!("{v:?}"),
        }
        assert_eq!(read_value(&mut r).unwrap(), Value::Simple("NEXT".into()));
    }

    #[test]
    fn a_closed_connection_is_an_error() {
        assert!(read_value(&mut std::io::Cursor::new(Vec::new())).is_err());
    }
}
