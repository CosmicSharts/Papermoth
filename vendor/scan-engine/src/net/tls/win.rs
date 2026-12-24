//! Windows' own encryption, called SChannel.

use super::PATIENCE;
use crate::net::http::Wire;
use crate::{Cancel, Trouble};
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Instant;
use windows::Win32::Foundation::{SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTEXT_EXPIRED, SEC_I_CONTINUE_NEEDED, SEC_I_INCOMPLETE_CREDENTIALS};
use windows::Win32::Security::Authentication::Identity::*;
use windows::Win32::Security::Credentials::SecHandle;
use windows::core::PCWSTR;

struct Tls {
    tcp: TcpStream,
    key: SecHandle,
    talk: Option<SecHandle>,
    /// The name of the scanner, ending in 0.
    host: Vec<u16>,
    /// What came, still encrypted.
    raw: Vec<u8>,
    /// `raw` ends in the middle of a parcel.
    short: bool,
    plain: Vec<u8>,
    at: usize,
    over: bool,
    sizes: SecPkgContext_StreamSizes,
}
// Safety: only ever used through `&mut self`; the handles belong to no thread.
unsafe impl Send for Tls {}

impl Drop for Tls {
    fn drop(&mut self) {
        // Safety: both were made below and are released once.
        unsafe {
            if let Some(t) = &self.talk {
                let _ = DeleteSecurityContext(t);
            }
            let _ = FreeCredentialsHandle(&self.key);
        }
    }
}

fn part(kind: u32, b: &mut [u8]) -> SecBuffer {
    SecBuffer { cbBuffer: b.len() as u32, BufferType: kind, pvBuffer: b.as_mut_ptr() as *mut _ }
}
fn list(b: &mut [SecBuffer]) -> SecBufferDesc {
    SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: b.len() as u32, pBuffers: b.as_mut_ptr() }
}

pub(super) fn wrap(tcp: TcpStream, host: &str, cancel: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
    let ask = SCHANNEL_CRED {
        dwVersion: SCHANNEL_CRED_VERSION,
        // Old scanners need the old kinds.
        grbitEnabledProtocols: SP_PROT_TLS1_0_CLIENT | SP_PROT_TLS1_1_CLIENT | SP_PROT_TLS1_2_CLIENT,
        dwFlags: SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS | SCH_CRED_NO_SERVERNAME_CHECK,
        ..Default::default()
    };
    let mut key = SecHandle::default();
    // Safety: every pointer is to something of ours that outlives the call.
    unsafe { AcquireCredentialsHandleW(PCWSTR::null(), UNISP_NAME_W, SECPKG_CRED_OUTBOUND, None, Some(&ask as *const _ as *const _), None, None, &mut key, None) }
        .map_err(|e| Trouble::Strange(format!("no secure context ({e})")))?;
    let mut t = Tls {
        tcp,
        key,
        talk: None,
        host: host.encode_utf16().chain([0]).collect(),
        raw: vec![],
        short: false,
        plain: vec![],
        at: 0,
        over: false,
        sizes: Default::default(),
    };
    let start = Instant::now();
    let mut buf = vec![0; 1 << 14];
    while !t.greet()? {
        loop {
            cancel.check()?;
            match t.tcp.read(&mut buf) {
                Ok(0) => return Err(Trouble::Dropped),
                Ok(n) => {
                    t.raw.extend_from_slice(&buf[..n]);
                    break;
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    if start.elapsed() > PATIENCE {
                        return Err(Trouble::Asleep);
                    }
                }
                Err(_) => return Err(Trouble::Dropped),
            }
        }
    }
    Ok(Box::new(t))
}

impl Tls {
    /// One step of the greeting. `true` when it is over, `false` when more has to come from the scanner.
    fn greet(&mut self) -> Result<bool, Trouble> {
        let want = ISC_REQ_SEQUENCE_DETECT | ISC_REQ_REPLAY_DETECT | ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM | ISC_REQ_MANUAL_CRED_VALIDATION;
        loop {
            let mut came = [part(SECBUFFER_TOKEN, &mut self.raw), SecBuffer::default()];
            let mut goes = [SecBuffer { BufferType: SECBUFFER_TOKEN, ..Default::default() }];
            let (came_list, mut goes_list) = (list(&mut came), list(&mut goes));
            let (mut new, mut got) = (SecHandle::default(), 0);
            // Safety: every pointer is to something of ours that outlives the call. What the system
            // makes for us is given back below.
            let r = unsafe {
                InitializeSecurityContextW(
                    Some(&self.key),
                    self.talk.as_ref().map(|t| t as *const _),
                    Some(self.host.as_ptr()),
                    want,
                    0,
                    0,
                    self.talk.is_some().then_some(&came_list as *const _),
                    0,
                    Some(&mut new),
                    Some(&mut goes_list),
                    &mut got,
                    None,
                )
            };
            if r == SEC_E_INCOMPLETE_MESSAGE {
                return Ok(false);
            }
            if r.is_ok() && self.talk.is_none() {
                self.talk = Some(new);
            }
            let mut sent = Ok(());
            if !goes[0].pvBuffer.is_null() {
                // Safety: the system says how long its own buffer is.
                unsafe {
                    sent = self.tcp.write_all(std::slice::from_raw_parts(goes[0].pvBuffer as *const u8, goes[0].cbBuffer as usize));
                    let _ = FreeContextBuffer(goes[0].pvBuffer);
                }
            }
            sent.map_err(|_| Trouble::Dropped)?;
            if r == SEC_I_INCOMPLETE_CREDENTIALS {
                // The scanner would like to know who we are. Going on without an answer is allowed.
                continue;
            }
            if r != SEC_E_OK && r != SEC_I_CONTINUE_NEEDED {
                return Err(Trouble::Strange(format!("secure greeting {:x}", r.0)));
            }
            let rest = if came[1].BufferType == SECBUFFER_EXTRA { came[1].cbBuffer as usize } else { 0 };
            self.raw.drain(..self.raw.len() - rest);
            if r == SEC_E_OK {
                let talk = self.talk.as_ref().ok_or(Trouble::Dropped)?;
                // Safety: the attribute asked for fills exactly this struct.
                unsafe { QueryContextAttributesW(talk, SECPKG_ATTR_STREAM_SIZES, &mut self.sizes as *mut _ as *mut _) }
                    .map_err(|e| Trouble::Strange(format!("secure sizes ({e})")))?;
                return Ok(true);
            }
            if self.raw.is_empty() {
                return Ok(false);
            }
        }
    }
}

impl Read for Tls {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.at < self.plain.len() {
                let n = out.len().min(self.plain.len() - self.at);
                out[..n].copy_from_slice(&self.plain[self.at..self.at + n]);
                self.at += n;
                return Ok(n);
            }
            if self.over {
                return Ok(0);
            }
            if self.raw.is_empty() || self.short {
                let mut buf = [0; 1 << 14];
                let n = self.tcp.read(&mut buf)?;
                self.over = n == 0;
                self.short = false;
                self.raw.extend_from_slice(&buf[..n]);
                continue;
            }
            let Some(talk) = &self.talk else { return Ok(0) };
            let mut b = [part(SECBUFFER_DATA, &mut self.raw), SecBuffer::default(), SecBuffer::default(), SecBuffer::default()];
            let l = list(&mut b);
            // Safety: the list and its buffers are ours and outlive the call, which works in place.
            let r = unsafe { DecryptMessage(talk, &l, 0, None) };
            if r == SEC_E_INCOMPLETE_MESSAGE {
                self.short = true;
                continue;
            }
            if r != SEC_E_OK && r != SEC_I_CONTEXT_EXPIRED {
                return Err(io::Error::new(ErrorKind::InvalidData, format!("secure read {:x}", r.0)));
            }
            self.over = r == SEC_I_CONTEXT_EXPIRED;
            (self.plain.clear(), self.at = 0);
            let mut rest = 0;
            for x in &b {
                match x.BufferType {
                    // Safety: the call leaves these pointing into `raw`.
                    SECBUFFER_DATA => self.plain.extend_from_slice(unsafe { std::slice::from_raw_parts(x.pvBuffer as *const u8, x.cbBuffer as usize) }),
                    SECBUFFER_EXTRA => rest = x.cbBuffer as usize,
                    _ => {}
                }
            }
            self.raw.drain(..self.raw.len() - rest);
        }
    }
}

impl Write for Tls {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let Some(talk) = &self.talk else { return Err(ErrorKind::NotConnected.into()) };
        let (head, tail) = (self.sizes.cbHeader as usize, self.sizes.cbTrailer as usize);
        let n = data.len().min(self.sizes.cbMaximumMessage as usize);
        let mut m = vec![0; head + n + tail];
        m[head..head + n].copy_from_slice(&data[..n]);
        let (h, rest) = m.split_at_mut(head);
        let (d, t) = rest.split_at_mut(n);
        let mut b = [part(SECBUFFER_STREAM_HEADER, h), part(SECBUFFER_DATA, d), part(SECBUFFER_STREAM_TRAILER, t), SecBuffer::default()];
        let l = list(&mut b);
        // Safety: the list and its buffers are ours and outlive the call, which works in place.
        let r = unsafe { EncryptMessage(talk, 0, &l, 0) };
        if r != SEC_E_OK {
            return Err(io::Error::new(ErrorKind::InvalidData, format!("secure write {:x}", r.0)));
        }
        let all: u32 = b[..3].iter().map(|b| b.cbBuffer).sum();
        self.tcp.write_all(&m[..all as usize])?;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
