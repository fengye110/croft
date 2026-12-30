use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
pub type Regs = BTreeMap<String, u32>;
fn checksum(b: &[u8]) -> u8 {
    b.iter().fold(0u8, |s, x| s.wrapping_add(*x))
}
fn decode(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut it = data.iter().copied();
    while let Some(b) = it.next() {
        match b {
            b'}' => out.push(it.next().context("truncated escape")? ^ 32),
            b'*' => {
                let n = it.next().context("missing RLE")?;
                ensure!((32..=126).contains(&n), "bad RLE");
                let c = *out.last().context("empty RLE")?;
                out.resize(out.len() + n as usize - 29, c)
            }
            _ => out.push(b),
        }
        ensure!(out.len() <= 1 << 20, "oversized response");
    }
    Ok(out)
}
pub struct Client {
    peer: SocketAddr,
    vstep: bool,
    vcontinue: bool,
    console: Vec<u8>,
    io: BufReader<TcpStream>,
    ack: bool,
    pub lost: bool,
    timeout: Duration,
    deadline: Instant,
    layout: Vec<(u32, String, usize)>,
    limit: usize,
    binary_write: bool,
}
impl Client {
    /// 实际连上的 GDB Server 地址，日志里用它显示解析后的 IP 与端口。
    pub fn peer(&self) -> SocketAddr {
        self.peer
    }

    /// 协商后的单条 RSP 报文最大字节数（PacketSize）。
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// 查询目标当前是否处于停机状态（仅发 `?`，不触发运行或单步）。
    pub fn query_stopped(&mut self) -> Result<bool> {
        Ok(stopped(&self.query("?")?))
    }

    /// 读取单个 4 字节对齐的 32 位小端寄存器（精确发送单条 `m<addr>,4`，禁止拆分）。
    pub fn read32(&mut self, addr: u32) -> Result<u32> {
        ensure!(addr % 4 == 0, "unaligned read32 address: {addr:#010x}");
        let cmd = format!("m{addr:x},4");
        ensure!(
            cmd.len() <= self.limit && self.limit >= 8,
            "RSP PacketSize ({}) too small for single 32-bit read at {addr:#010x}",
            self.limit
        );
        let reply = self.query(&cmd)?;
        let bytes = hex::decode(&reply)
            .with_context(|| format!("invalid hex in read32({addr:#010x}) reply: {reply:?}"))?;
        ensure!(
            bytes.len() == 4,
            "short read32({addr:#010x}): expected 4 bytes, got {}",
            bytes.len()
        );
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    /// 写入单个 4 字节对齐的 32 位小端寄存器（精确发送单条 `M<addr>,4:<hex>`，禁止拆分）。
    pub fn write32(&mut self, addr: u32, val: u32) -> Result<()> {
        ensure!(addr % 4 == 0, "unaligned write32 address: {addr:#010x}");
        let cmd = format!("M{addr:x},4:{}", hex::encode(val.to_le_bytes()));
        ensure!(
            cmd.len() <= self.limit,
            "RSP PacketSize ({}) too small for single 32-bit write at {addr:#010x}",
            self.limit
        );
        self.ok(&cmd)
    }

    /// 以单条多字节 `m<addr>,<4*count>` 报文批量读取连续 32 位小端字（如 `SSI DR0..DR35`）。
    pub fn read_words(&mut self, addr: u32, count: usize) -> Result<Vec<u32>> {
        ensure!(addr % 4 == 0, "unaligned read_words address: {addr:#010x}");
        if count == 0 {
            return Ok(Vec::new());
        }
        let byte_len = count.checked_mul(4).context("read_words overflow")?;
        let cmd = format!("m{addr:x},{byte_len:x}");
        ensure!(
            cmd.len() <= self.limit && byte_len * 2 <= self.limit,
            "RSP PacketSize ({}) too small for read_words({addr:#010x}, {count})",
            self.limit
        );
        let reply = self.query(&cmd)?;
        let bytes = hex::decode(&reply)
            .with_context(|| format!("invalid hex in read_words({addr:#010x}, {count})"))?;
        ensure!(
            bytes.len() == byte_len,
            "short read_words({addr:#010x}): expected {byte_len} bytes, got {}",
            bytes.len()
        );
        Ok(bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect())
    }

    /// 以单条多字节 `X`（二进制）或回退 `M`（十六进制）报文批量写入连续 32 位小端字
    /// （如 `SSI DR0..DR30`、`UART STHR0..STHR15`）。
    pub fn write_words(&mut self, addr: u32, words: &[u32]) -> Result<()> {
        ensure!(addr % 4 == 0, "unaligned write_words address: {addr:#010x}");
        if words.is_empty() {
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(words.len() * 4);
        for &w in words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        self.write_single_packet(addr, &bytes)
    }

    pub fn write_reg(&mut self, key: &str, value: u32) -> Result<()> {
        let idx = self
            .layout
            .iter()
            .find(|r| r.1 == key && r.2 == 4)
            .context("no such register")?
            .0;
        self.ok(&format!("P{idx:x}={}", hex::encode(value.to_le_bytes())))
    }

    /// 读取单个 32 位寄存器（优先 `p<idx>` 单包读取，远端不支持时自动回退到 `g`）。
    pub fn read_reg(&mut self, key: &str) -> Result<u32> {
        let idx = self
            .layout
            .iter()
            .find(|r| r.1 == key && r.2 == 4)
            .context("no such register")?
            .0;
        let reply = self.query(&format!("p{idx:x}"))?;
        if reply.len() == 8
            && reply.is_ascii()
            && !reply.contains(['x', 'X'])
            && let Ok(bytes) = hex::decode(&reply)
            && bytes.len() == 4
        {
            return Ok(u32::from_le_bytes(bytes.try_into().unwrap()));
        }
        let all = self.regs()?;
        all.get(key)
            .copied()
            .with_context(|| format!("register {key} unavailable"))
    }

    pub fn connect(host: &str, connect: u64, timeout: u64) -> Result<Self> {
        let s = host
            .to_socket_addrs()?
            .take(4)
            .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_millis(connect)).ok())
            .context("connection failed")?;
        let peer = s.peer_addr()?;
        s.set_nodelay(true)?;
        let timeout = Duration::from_millis(timeout);
        s.set_write_timeout(Some(timeout))?;
        Ok(Self {
            peer,
            io: BufReader::new(s),
            console: vec![],
            ack: true,
            vstep: false,
            vcontinue: false,
            lost: false,
            timeout,
            deadline: Instant::now(),
            layout: vec![],
            limit: 256,
            binary_write: true,
        })
    }
    fn write(&mut self, d: &[u8]) -> Result<()> {
        ensure!(!self.lost, "connection lost");
        self.io
            .get_mut()
            .write_all(d)
            .inspect_err(|_| self.lost = true)?;
        Ok(())
    }
    fn byte(&mut self) -> Result<u8> {
        let mut b = [0];
        if self.io.buffer().is_empty() {
            let t = self.deadline.saturating_duration_since(Instant::now());
            ensure!(!t.is_zero(), "RSP timeout");
            self.io.get_ref().set_read_timeout(Some(t))?;
        }
        self.io.read_exact(&mut b)?;
        Ok(b[0])
    }
    fn send_raw(&mut self, s: &[u8]) -> Result<()> {
        ensure!(s.len() <= self.limit, "packet too large");
        self.deadline = Instant::now() + self.timeout;
        let mut frame = Vec::with_capacity(s.len() + 4);
        frame.push(b'$');
        frame.extend_from_slice(s);
        let tail = format!("#{:02x}", checksum(s));
        frame.extend_from_slice(tail.as_bytes());
        for _ in 0..3 {
            self.write(&frame)?;
            if !self.ack {
                return Ok(());
            }
            match self.byte()? {
                b'+' => return Ok(()),
                b'-' => continue,
                _ => bail!("expected ACK"),
            }
        }
        bail!("repeated NAK")
    }
    fn send(&mut self, s: &str) -> Result<()> {
        self.send_raw(s.as_bytes())
    }
    fn response(&mut self) -> Result<String> {
        for _ in 0..128 {
            ensure!(self.byte()? == b'$', "bad RSP header");
            let mut raw = Vec::new();
            loop {
                let c = self.byte()?;
                if c == b'#' {
                    break;
                }
                ensure!(raw.len() < 1 << 20, "RSP overflow");
                raw.push(c);
            }
            let chk = [self.byte()?, self.byte()?];
            if hex::decode(chk)?[0] != checksum(&raw) {
                ensure!(self.ack, "bad checksum");
                self.write(b"-")?;
                continue;
            }
            if self.ack {
                self.write(b"+")?
            }
            let v = String::from_utf8(decode(&raw)?)?;
            if let Some(s) = v.strip_prefix('O')
                && v != "OK"
                && let Ok(bytes) = hex::decode(s)
            {
                if self.console.len() + bytes.len() <= 65536 {
                    self.console.extend(bytes);
                }
                continue;
            }
            return Ok(v);
        }
        bail!("response limit")
    }
    pub fn version(&mut self) -> Result<String> {
        self.console.clear();
        let reply = self.query("qRcmd,76657273696f6e")?;
        ensure!(!reply.is_empty(), "qRcmd not supported");
        if reply != "OK" {
            self.console.extend(hex::decode(reply)?)
        }
        Ok(String::from_utf8_lossy(&self.console)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect())
    }
    pub fn query(&mut self, s: &str) -> Result<String> {
        self.query_raw(s.as_bytes())
    }
    fn query_raw(&mut self, s: &[u8]) -> Result<String> {
        let r = self
            .send_raw(s)
            .and_then(|_| self.response())
            .inspect_err(|_| self.lost = true)?;
        ensure!(
            !(r.starts_with('E') && (r.len() == 3 || r.starts_with("E."))),
            "remote error {r}"
        );
        Ok(r)
    }
    fn write_single_packet(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        if self.binary_write {
            let mut pkt = format!("X{addr:x},{:x}:", data.len()).into_bytes();
            for &b in data {
                if matches!(b, b'#' | b'$' | b'*' | b'}') {
                    pkt.push(b'}');
                    pkt.push(b ^ 0x20);
                } else {
                    pkt.push(b);
                }
            }
            if pkt.len() <= self.limit {
                let r = self.query_raw(&pkt)?;
                if r == "OK" {
                    return Ok(());
                }
                if r.is_empty() {
                    // 远端不支持二进制 X 写包，自动降级为十六进制 M 写包并记住
                    self.binary_write = false;
                } else {
                    bail!("remote rejected X write: {r}");
                }
            }
        }
        let cmd = format!("M{addr:x},{:x}:{}", data.len(), hex::encode(data));
        ensure!(
            cmd.len() <= self.limit,
            "RSP PacketSize ({}) too small for single write at {addr:#010x} ({}B)",
            self.limit,
            data.len()
        );
        self.ok(&cmd)
    }
    pub fn ok(&mut self, s: &str) -> Result<()> {
        ensure!(self.query(s)? == "OK", "remote rejected operation");
        Ok(())
    }
    pub fn run(&mut self, step: bool) -> Result<()> {
        self.send(match step {
            true if self.vstep => "vCont;s",
            false if self.vcontinue => "vCont;c",
            true => "s",
            false => "c",
        })
        .inspect_err(|_| self.lost = true)
    }
    pub fn interrupt(&mut self) -> Result<()> {
        self.write(&[3])
    }
    pub fn poll(&mut self) -> Result<Option<String>> {
        if self.io.buffer().is_empty() {
            self.io
                .get_ref()
                .set_read_timeout(Some(Duration::from_millis(8)))?;
            match self.io.get_ref().peek(&mut [0]) {
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
                Ok(0) => bail!("EOF"),
                _ => (),
            }
        }
        self.deadline = Instant::now() + self.timeout;
        self.response().map(Some)
    }
    pub fn mem(&mut self, mut addr: u32, n: usize) -> Result<Vec<u8>> {
        ensure!(n <= (1 << 20) && addr as u64 + n as u64 <= 1 << 32, "range");
        let mut b = Vec::with_capacity(n);
        let max_chunk = (self.limit.saturating_sub(16) / 2).clamp(1, 8192);
        while b.len() < n {
            let len = (n - b.len()).min(max_chunk);
            let part = hex::decode(self.query(&format!("m{addr:x},{len:x}"))?)?;
            ensure!(part.len() == len, "short memory read");
            b.extend(part);
            addr = addr.wrapping_add(len as u32)
        }
        Ok(b)
    }
    pub fn write_mem(&mut self, mut addr: u32, data: &[u8]) -> Result<()> {
        ensure!(
            addr as u64 + data.len() as u64 <= 1 << 32,
            "write range overflow"
        );
        let mut off = 0;
        while off < data.len() {
            if self.binary_write {
                // 按实际转义后长度尽可能填满单条 X 报文（上限 14 KiB，在 J-Link 16 KiB PacketSize 下提速 3.5x）
                let budget = self.limit.saturating_sub(28);
                let max_raw = (data.len() - off).min(14 * 1024);
                let mut esc_used = 0usize;
                let mut take = 0usize;
                while take < max_raw {
                    let b = data[off + take];
                    let cost = if matches!(b, b'#' | b'$' | b'*' | b'}') {
                        2
                    } else {
                        1
                    };
                    if esc_used + cost > budget {
                        break;
                    }
                    esc_used += cost;
                    take += 1;
                }
                if take > 0 {
                    let chunk = &data[off..off + take];
                    let mut pkt = Vec::with_capacity(24 + esc_used);
                    pkt.extend_from_slice(format!("X{addr:x},{take:x}:").as_bytes());
                    for &b in chunk {
                        if matches!(b, b'#' | b'$' | b'*' | b'}') {
                            pkt.push(b'}');
                            pkt.push(b ^ 0x20);
                        } else {
                            pkt.push(b);
                        }
                    }
                    let r = self.query_raw(&pkt)?;
                    if r == "OK" {
                        addr = addr
                            .checked_add(take as u32)
                            .context("write range overflow")?;
                        off += take;
                        continue;
                    }
                    if r.is_empty() {
                        // 远端不支持二进制 X 写包，降级为十六进制 M 并继续写同一段数据
                        self.binary_write = false;
                    } else {
                        bail!("remote rejected X write: {r}");
                    }
                }
            }
            let max = (self.limit.saturating_sub(24) / 2).clamp(1, 4096);
            let len = (data.len() - off).min(max);
            let chunk = &data[off..off + len];
            self.write_single_packet(addr, chunk)?;
            addr = addr
                .checked_add(len as u32)
                .context("write range overflow")?;
            off += len;
        }
        Ok(())
    }
    pub fn word(&mut self, a: u32) -> Result<u32> {
        Ok(u32::from_le_bytes(self.mem(a, 4)?.try_into().unwrap()))
    }
    pub fn xml(&mut self, object: &str, name: &str) -> Result<String> {
        ensure!(
            name.len() < 128
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)),
            "invalid annex"
        );
        let mut buf = String::new();
        while buf.len() < 1 << 20 {
            let v = self.query(&format!("qXfer:{object}:read:{name}:{:x},100", buf.len()))?;
            if let Some(last) = v.strip_prefix('l') {
                buf.push_str(last);
                return Ok(buf);
            }
            let s = v.strip_prefix('m').context("invalid XML packet")?;
            ensure!(!s.is_empty(), "empty chunk");
            buf.push_str(s)
        }
        bail!("large XML")
    }
    fn features(&mut self, name: &str, depth: u8, budget: &mut usize) -> Result<()> {
        ensure!(depth < 8 && *budget > 0, "include limit");
        *budget -= 1;
        let xml = self.xml("features", name)?;
        // QEMU may emit an unbound xi prefix. Includes are resolved only via RSP.
        let xml = xml.replace("<xi:include ", "<include ");
        let doc = roxmltree::Document::parse_with_options(
            &xml,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                nodes_limit: 4096,
            },
        )?;
        for n in doc.descendants().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "include" => {
                    self.features(n.attribute("href").context("href")?, depth + 1, budget)?
                }
                "reg" => {
                    let idx = n
                        .attribute("regnum")
                        .map(str::parse)
                        .transpose()?
                        .unwrap_or_else(|| self.layout.last().map_or(0, |r| r.0 + 1));
                    let bits: usize = n.attribute("bitsize").context("bitsize")?.parse()?;
                    ensure!(
                        idx < 65536
                            && bits > 0
                            && bits <= 512
                            && bits.is_multiple_of(8)
                            && self.layout.len() < 256,
                        "invalid register"
                    );
                    let s = n.attribute("name").context("name")?.to_ascii_lowercase();
                    let key = match s.as_str() {
                        "r13" => "sp",
                        "r14" => "lr",
                        "r15" => "pc",
                        x => x,
                    }
                    .to_owned();
                    ensure!(
                        !self.layout.iter().any(|r| r.0 == idx || r.1 == key),
                        "duplicate register"
                    );
                    self.layout.push((idx, key, bits / 8));
                }
                _ => (),
            }
        }
        Ok(())
    }
    pub fn init(&mut self, profile: Option<&str>) -> Result<bool> {
        let f = self.query("qSupported:xmlRegisters=arm")?;
        let has = |v| f.split(';').any(|k| k == v);
        if let Some(size) = f.split(';').find_map(|s| s.strip_prefix("PacketSize=")) {
            self.limit = usize::from_str_radix(size, 16)?.min(65536);
        }
        if has("QStartNoAckMode+") && self.query("QStartNoAckMode")? == "OK" {
            self.ack = false
        }
        ensure!(stopped(&self.query("?")?), "expected stopped target");
        let names = (0..13)
            .map(|i| format!("r{i}"))
            .chain(["sp", "lr", "pc", "xpsr", "msp", "psp"].map(String::from))
            .collect::<Vec<_>>();
        if has("qXfer:features:read+") {
            self.features("target.xml", 0, &mut 32)?;
            self.layout.sort_by_key(|r| r.0)
        } else {
            ensure!(
                profile == Some("m3-lab-v1"),
                "missing XML or verified registerProfile"
            );
            self.layout = names
                .iter()
                .enumerate()
                .map(|(i, k)| (i as u32, k.clone(), 4))
                .collect()
        }
        for name in &names[..17] {
            ensure!(
                self.layout.iter().any(|r| r.1 == *name && r.2 == 4),
                "missing {name}"
            )
        }
        let id = self.word(0xe000ed00)?;
        ensure!(is_m3(id), "not Cortex-M3: {id:#010x}");
        if has("vContSupported+") {
            let actions = self.query("vCont?")?;
            self.vstep = actions.split(';').any(|v| v == "s");
            self.vcontinue = actions.split(';').any(|v| v == "c");
        }
        Ok(has("qXfer:memory-map:read+"))
    }
    pub fn regs(&mut self) -> Result<Regs> {
        let g = self.query("g")?;
        ensure!(g.is_ascii(), "non ASCII g");
        let packed = self.layout.iter().map(|r| r.2 * 2).sum::<usize>() == g.len();
        let mut off = 0;
        let mut regs = Regs::new();
        for (i, k, len) in self.layout.clone() {
            let v = if packed {
                let start = off;
                off += len * 2;
                g[start..off].to_owned()
            } else {
                self.query(&format!("p{i:x}"))?
            };
            if len <= 4 && v.len() == len * 2 && !v.contains(['x', 'X']) {
                let mut b = [0; 4];
                hex::decode_to_slice(v, &mut b[..len])?;
                regs.insert(k, u32::from_le_bytes(b));
            }
        }
        ensure!(
            regs.contains_key("pc") && regs.contains_key("xpsr"),
            "PC or xPSR unavailable"
        );
        Ok(regs)
    }
}
pub fn stopped(s: &str) -> bool {
    matches!(s.as_bytes(),[b'S'|b'T',a,b,..] if a.is_ascii_hexdigit()&&b.is_ascii_hexdigit())
}
fn is_m3(id: u32) -> bool {
    id & 0xff00fff0 == 0x4100c230
}
#[test]
fn wire() {
    assert_eq!(checksum(b"Z1,8001230,2"), 0x73);
    assert_eq!(decode(b"a* ").unwrap(), b"aaaa");
    assert!(decode(b"}").is_err());
    assert!(is_m3(0x412fc230));
    assert!(!is_m3(0x410fc240));
}
