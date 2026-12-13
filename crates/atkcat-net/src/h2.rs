//! Minimal, zero-bloat HTTP/2 (RFC 9113) client framing and HPACK (RFC 7541) codec.
//!
//! Used automatically when `rustls` negotiates `h2` via ALPN, with seamless fallback
//! to HTTP/1.1 otherwise.

use std::io::{Read, Write};

use crate::http::{HttpMethod, HttpRequest, HttpResponse, NetError};

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

const FRAME_DATA: u8 = 0x0;
const FRAME_HEADERS: u8 = 0x1;
const FRAME_RST_STREAM: u8 = 0x3;
const FRAME_SETTINGS: u8 = 0x4;
const FRAME_PING: u8 = 0x6;
const FRAME_GOAWAY: u8 = 0x7;
const FRAME_WINDOW_UPDATE: u8 = 0x8;

const FLAG_END_STREAM: u8 = 0x1;
const FLAG_ACK: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;
const FLAG_PADDED: u8 = 0x8;
const FLAG_PRIORITY: u8 = 0x20;

#[derive(Debug, Clone)]
pub struct H2Frame {
    pub ty: u8,
    pub flags: u8,
    pub stream_id: u32,
    pub payload: Vec<u8>,
}

pub fn write_frame<W: Write>(w: &mut W, frame: &H2Frame) -> std::io::Result<()> {
    let len = frame.payload.len();
    let hdr = [
        ((len >> 16) & 0xff) as u8,
        ((len >> 8) & 0xff) as u8,
        (len & 0xff) as u8,
        frame.ty,
        frame.flags,
        ((frame.stream_id >> 24) & 0x7f) as u8,
        ((frame.stream_id >> 16) & 0xff) as u8,
        ((frame.stream_id >> 8) & 0xff) as u8,
        (frame.stream_id & 0xff) as u8,
    ];
    w.write_all(&hdr)?;
    if !frame.payload.is_empty() {
        w.write_all(&frame.payload)?;
    }
    Ok(())
}

pub fn read_frame<R: Read>(r: &mut R) -> Result<H2Frame, NetError> {
    let mut hdr = [0u8; 9];
    r.read_exact(&mut hdr)?;
    let len = ((hdr[0] as usize) << 16) | ((hdr[1] as usize) << 8) | (hdr[2] as usize);
    if len > 16 * 1024 * 1024 {
        return Err(NetError::MalformedResponse("HTTP/2 frame too large".into()));
    }
    let ty = hdr[3];
    let flags = hdr[4];
    let stream_id = (((hdr[5] & 0x7f) as u32) << 24)
        | ((hdr[6] as u32) << 16)
        | ((hdr[7] as u32) << 8)
        | (hdr[8] as u32);
    let mut payload = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut payload)?;
    }
    Ok(H2Frame {
        ty,
        flags,
        stream_id,
        payload,
    })
}

/// Sends a single HTTP/2 request on a freshly negotiated `h2` stream and reads the response.
pub fn send_h2_request<S: Read + Write>(
    stream: &mut S,
    req: &HttpRequest,
    method: HttpMethod,
    user_agent: &str,
    cookie_header: Option<&str>,
    if_none_match: Option<&str>,
    if_modified_since: Option<&str>,
) -> Result<HttpResponse, NetError> {
    stream.write_all(PREFACE)?;
    // Send empty client SETTINGS (disable push: id=2 val=0)
    let settings_payload = [0, 2, 0, 0, 0, 0];
    write_frame(
        stream,
        &H2Frame {
            ty: FRAME_SETTINGS,
            flags: 0,
            stream_id: 0,
            payload: settings_payload.to_vec(),
        },
    )?;

    let stream_id = 1u32;
    let hpack_block = encode_request_headers(
        req,
        method,
        user_agent,
        cookie_header,
        if_none_match,
        if_modified_since,
    );
    let end_stream = if req.body.is_empty() { FLAG_END_STREAM } else { 0 };
    write_frame(
        stream,
        &H2Frame {
            ty: FRAME_HEADERS,
            flags: FLAG_END_HEADERS | end_stream,
            stream_id,
            payload: hpack_block,
        },
    )?;
    if !req.body.is_empty() {
        write_frame(
            stream,
            &H2Frame {
                ty: FRAME_DATA,
                flags: FLAG_END_STREAM,
                stream_id,
                payload: req.body.clone(),
            },
        )?;
    }
    stream.flush()?;

    let mut dyn_table: Vec<(String, String)> = Vec::new();
    let mut status = 200u16;
    let mut headers = Vec::new();
    let mut body = Vec::new();
    let mut header_block = Vec::new();

    loop {
        let frame = read_frame(stream)?;
        match frame.ty {
            FRAME_SETTINGS => {
                if (frame.flags & FLAG_ACK) == 0 {
                    write_frame(
                        stream,
                        &H2Frame {
                            ty: FRAME_SETTINGS,
                            flags: FLAG_ACK,
                            stream_id: 0,
                            payload: Vec::new(),
                        },
                    )?;
                    let _ = stream.flush();
                }
            }
            FRAME_PING => {
                if (frame.flags & FLAG_ACK) == 0 {
                    write_frame(
                        stream,
                        &H2Frame {
                            ty: FRAME_PING,
                            flags: FLAG_ACK,
                            stream_id: 0,
                            payload: frame.payload,
                        },
                    )?;
                    let _ = stream.flush();
                }
            }
            FRAME_HEADERS if frame.stream_id == stream_id => {
                let slice = strip_padding_and_priority(&frame.payload, frame.flags)?;
                header_block.extend_from_slice(slice);
                if (frame.flags & FLAG_END_HEADERS) != 0 {
                    let decoded = decode_hpack_block(&header_block, &mut dyn_table)?;
                    header_block.clear();
                    for (k, v) in decoded {
                        if k == ":status" {
                            status = v.parse::<u16>().unwrap_or(200);
                        } else if !k.starts_with(':') {
                            headers.push((k, v));
                        }
                    }
                }
                if (frame.flags & FLAG_END_STREAM) != 0 {
                    break;
                }
            }
            FRAME_DATA if frame.stream_id == stream_id => {
                let slice = strip_data_padding(&frame.payload, frame.flags)?;
                body.extend_from_slice(slice);
                if !slice.is_empty() {
                    let inc = slice.len() as u32;
                    let win = inc.to_be_bytes();
                    let _ = write_frame(
                        stream,
                        &H2Frame {
                            ty: FRAME_WINDOW_UPDATE,
                            flags: 0,
                            stream_id: 0,
                            payload: win.to_vec(),
                        },
                    );
                    let _ = write_frame(
                        stream,
                        &H2Frame {
                            ty: FRAME_WINDOW_UPDATE,
                            flags: 0,
                            stream_id,
                            payload: win.to_vec(),
                        },
                    );
                    let _ = stream.flush();
                }
                if (frame.flags & FLAG_END_STREAM) != 0 {
                    break;
                }
            }
            FRAME_RST_STREAM if frame.stream_id == stream_id => {
                return Err(NetError::MalformedResponse("HTTP/2 stream reset".into()));
            }
            FRAME_GOAWAY => {
                break;
            }
            _ => {}
        }
    }

    Ok(HttpResponse {
        status,
        reason: String::new(),
        final_url: req.url.clone(),
        headers,
        body,
    })
}

fn strip_padding_and_priority(payload: &[u8], flags: u8) -> Result<&[u8], NetError> {
    let mut start = 0usize;
    let mut end = payload.len();
    if (flags & FLAG_PADDED) != 0 {
        if payload.is_empty() {
            return Err(NetError::MalformedResponse("invalid padded HEADERS".into()));
        }
        let pad = payload[0] as usize;
        start += 1;
        end = end.saturating_sub(pad);
    }
    if (flags & FLAG_PRIORITY) != 0 {
        start += 5;
    }
    if start > end {
        return Err(NetError::MalformedResponse("invalid HEADERS bounds".into()));
    }
    Ok(&payload[start..end])
}

fn strip_data_padding(payload: &[u8], flags: u8) -> Result<&[u8], NetError> {
    if (flags & FLAG_PADDED) == 0 {
        return Ok(payload);
    }
    if payload.is_empty() {
        return Err(NetError::MalformedResponse("invalid padded DATA".into()));
    }
    let pad = payload[0] as usize;
    let end = payload.len().saturating_sub(pad);
    if 1 > end {
        return Err(NetError::MalformedResponse("invalid DATA padding".into()));
    }
    Ok(&payload[1..end])
}

fn encode_request_headers(
    req: &HttpRequest,
    method: HttpMethod,
    user_agent: &str,
    cookie_header: Option<&str>,
    if_none_match: Option<&str>,
    if_modified_since: Option<&str>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    let m_idx = match method {
        HttpMethod::Get => Some(2),
        HttpMethod::Post => Some(3),
        _ => None,
    };
    if let Some(idx) = m_idx {
        out.push(0x80 | idx);
    } else {
        encode_literal_header(&mut out, ":method", method_str(method));
    }

    let scheme_idx = if req.url.scheme == "https" { 7 } else { 6 };
    out.push(0x80 | scheme_idx);

    let path = req.url.request_target();
    if path == "/" {
        out.push(0x80 | 4);
    } else {
        encode_literal_header(&mut out, ":path", &path);
    }

    let authority = if req.url.port.is_some() {
        format!("{}:{}", req.url.host, req.url.effective_port())
    } else {
        req.url.host.clone()
    };
    encode_literal_header(&mut out, ":authority", &authority);
    encode_literal_header(&mut out, "user-agent", user_agent);
    encode_literal_header(&mut out, "accept", "text/html,application/xhtml+xml,text/css,*/*;q=0.8");
    encode_literal_header(&mut out, "accept-encoding", "gzip, deflate, br");

    if let Some(c) = cookie_header {
        encode_literal_header(&mut out, "cookie", c);
    }
    if let Some(etag) = if_none_match {
        encode_literal_header(&mut out, "if-none-match", etag);
    }
    if let Some(lm) = if_modified_since {
        encode_literal_header(&mut out, "if-modified-since", lm);
    }
    for (k, v) in &req.headers {
        encode_literal_header(&mut out, &k.to_ascii_lowercase(), v);
    }
    out
}

fn method_str(m: HttpMethod) -> &'static str {
    match m {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Delete => "DELETE",
    }
}

fn encode_literal_header(out: &mut Vec<u8>, name: &str, value: &str) {
    out.push(0x00); // Literal Header Field without Indexing, new name
    encode_hpack_str(out, name.as_bytes());
    encode_hpack_str(out, value.as_bytes());
}

fn encode_hpack_str(out: &mut Vec<u8>, s: &[u8]) {
    encode_hpack_int(out, 0x00, 7, s.len());
    out.extend_from_slice(s);
}

fn encode_hpack_int(out: &mut Vec<u8>, prefix_mask: u8, prefix_bits: u8, mut val: usize) {
    let max_prefix = (1usize << prefix_bits) - 1;
    if val < max_prefix {
        out.push(prefix_mask | (val as u8));
        return;
    }
    out.push(prefix_mask | (max_prefix as u8));
    val -= max_prefix;
    while val >= 128 {
        out.push(((val & 0x7f) as u8) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

fn decode_hpack_int(data: &[u8], pos: &mut usize, prefix_bits: u8) -> Result<usize, NetError> {
    if *pos >= data.len() {
        return Err(NetError::MalformedResponse("truncated HPACK integer".into()));
    }
    let mask = ((1u16 << prefix_bits) - 1) as u8;
    let first = data[*pos] & mask;
    *pos += 1;
    let mut val = first as usize;
    if first < mask {
        return Ok(val);
    }
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() {
            return Err(NetError::MalformedResponse("truncated HPACK varint".into()));
        }
        let b = data[*pos];
        *pos += 1;
        val += ((b & 0x7f) as usize) << shift;
        if (b & 0x80) == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(NetError::MalformedResponse("HPACK integer overflow".into()));
        }
    }
    Ok(val)
}

fn decode_hpack_str(data: &[u8], pos: &mut usize) -> Result<String, NetError> {
    if *pos >= data.len() {
        return Err(NetError::MalformedResponse("truncated HPACK string".into()));
    }
    let huffman = (data[*pos] & 0x80) != 0;
    let len = decode_hpack_int(data, pos, 7)?;
    if *pos + len > data.len() {
        return Err(NetError::MalformedResponse("HPACK string out of bounds".into()));
    }
    let slice = &data[*pos..*pos + len];
    *pos += len;
    if huffman {
        decode_huffman(slice)
    } else {
        Ok(String::from_utf8_lossy(slice).into_owned())
    }
}

fn lookup_hpack_index(idx: usize, dyn_table: &[(String, String)]) -> Option<(String, String)> {
    if idx == 0 {
        return None;
    }
    if idx <= STATIC_TABLE.len() {
        let (k, v) = STATIC_TABLE[idx - 1];
        return Some((k.to_string(), v.to_string()));
    }
    let dyn_idx = idx - STATIC_TABLE.len() - 1;
    dyn_table.get(dyn_idx).cloned()
}

fn decode_hpack_block(
    data: &[u8],
    dyn_table: &mut Vec<(String, String)>,
) -> Result<Vec<(String, String)>, NetError> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos < data.len() {
        let b = data[pos];
        if (b & 0x80) != 0 {
            let idx = decode_hpack_int(data, &mut pos, 7)?;
            if let Some(pair) = lookup_hpack_index(idx, dyn_table) {
                out.push(pair);
            }
        } else if (b & 0xc0) == 0x40 {
            let idx = decode_hpack_int(data, &mut pos, 6)?;
            let name = if idx == 0 {
                decode_hpack_str(data, &mut pos)?
            } else {
                lookup_hpack_index(idx, dyn_table)
                    .map(|(k, _)| k)
                    .unwrap_or_default()
            };
            let val = decode_hpack_str(data, &mut pos)?;
            dyn_table.insert(0, (name.clone(), val.clone()));
            if dyn_table.len() > 128 {
                dyn_table.pop();
            }
            out.push((name, val));
        } else if (b & 0xe0) == 0x20 {
            let _max_size = decode_hpack_int(data, &mut pos, 5)?;
        } else {
            let idx = decode_hpack_int(data, &mut pos, 4)?;
            let name = if idx == 0 {
                decode_hpack_str(data, &mut pos)?
            } else {
                lookup_hpack_index(idx, dyn_table)
                    .map(|(k, _)| k)
                    .unwrap_or_default()
            };
            let val = decode_hpack_str(data, &mut pos)?;
            out.push((name, val));
        }
    }
    Ok(out)
}

const STATIC_TABLE: &[(&str, &str)] = &[
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

fn decode_huffman(input: &[u8]) -> Result<String, NetError> {
    // RFC 7541 Appendix B canonical Huffman codes (code, bit_len) for symbols 0..=255 (EOS=256)
    let mut out = Vec::with_capacity(input.len() * 2);
    let mut acc: u64 = 0;
    let mut bits: u8 = 0;

    for &byte in input {
        acc = (acc << 8) | (byte as u64);
        bits += 8;
        while bits >= 5 {
            let mut matched = false;
            for (sym, &(code, blen)) in HUFFMAN_TABLE.iter().enumerate() {
                if blen <= bits {
                    let shift = bits - blen;
                    if ((acc >> shift) & ((1u64 << blen) - 1)) == code {
                        if sym == 256 {
                            return Ok(String::from_utf8_lossy(&out).into_owned());
                        }
                        out.push(sym as u8);
                        bits -= blen;
                        acc &= (1u64 << bits).wrapping_sub(1);
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                break;
            }
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

// RFC 7541 Appendix B Huffman table (symbols 0..=256)
const HUFFMAN_TABLE: [(u64, u8); 257] = [
    (0x1ff8, 13), (0x7fffd8, 23), (0xfffffe2, 28), (0xfffffe3, 28),
    (0xfffffe4, 28), (0xfffffe5, 28), (0xfffffe6, 28), (0xfffffe7, 28),
    (0xfffffe8, 28), (0xffffea, 24), (0x3ffffffc, 30), (0xfffffe9, 28),
    (0xfffffea, 28), (0x3ffffffd, 30), (0xfffffeb, 28), (0xfffffec, 28),
    (0xfffffed, 28), (0xfffffee, 28), (0xfffffef, 28), (0xffffff0, 28),
    (0xffffff1, 28), (0xffffff2, 28), (0x3ffffffe, 30), (0xffffff3, 28),
    (0xffffff4, 28), (0xffffff5, 28), (0xffffff6, 28), (0xffffff7, 28),
    (0xffffff8, 28), (0xffffff9, 28), (0xffffffa, 28), (0xffffffb, 28),
    (0x14, 6), (0x3f8, 10), (0x3f9, 10), (0xffa, 12),
    (0x1ff9, 13), (0x15, 6), (0xf8, 8), (0x7fa, 11),
    (0x3fa, 10), (0x3fb, 10), (0xf9, 8), (0x7fb, 11),
    (0xfa, 8), (0x16, 6), (0x17, 6), (0x18, 6),
    (0x0, 5), (0x1, 5), (0x2, 5), (0x19, 6),
    (0x1a, 6), (0x1b, 6), (0x1c, 6), (0x1d, 6),
    (0x1e, 6), (0x1f, 6), (0x5c, 7), (0xfb, 8),
    (0x7ffc, 15), (0x20, 6), (0xffb, 12), (0x3fc, 10),
    (0x1ffa, 13), (0x21, 6), (0x5d, 7), (0x5e, 7),
    (0x5f, 7), (0x60, 7), (0x61, 7), (0x62, 7),
    (0x63, 7), (0x64, 7), (0x65, 7), (0x66, 7),
    (0x67, 7), (0x68, 7), (0x69, 7), (0x6a, 7),
    (0x6b, 7), (0x6c, 7), (0x6d, 7), (0x6e, 7),
    (0x6f, 7), (0x70, 7), (0x71, 7), (0x72, 7),
    (0xfc, 8), (0x73, 7), (0xfd, 8), (0x1ffb, 13),
    (0x7fff0, 19), (0x1ffc, 13), (0x3ffc, 14), (0x22, 6),
    (0x7ffd, 15), (0x3, 5), (0x23, 6), (0x4, 5),
    (0x24, 6), (0x5, 5), (0x25, 6), (0x26, 6),
    (0x27, 6), (0x6, 5), (0x74, 7), (0x75, 7),
    (0x28, 6), (0x29, 6), (0x2a, 6), (0x7, 5),
    (0x2b, 6), (0x76, 7), (0x2c, 6), (0x8, 5),
    (0x9, 5), (0x2d, 6), (0x77, 7), (0x78, 7),
    (0x79, 7), (0x7a, 7), (0x7b, 7), (0x7ffe, 15),
    (0x7fc, 11), (0x3ffd, 14), (0x1ffd, 13), (0xffffffc, 28),
    (0xfffe6, 20), (0x3fffd2, 22), (0xfffe7, 20), (0xfffe8, 20),
    (0x3fffd3, 22), (0x3fffd4, 22), (0x3fffd5, 22), (0x7fffd9, 23),
    (0x3fffd6, 22), (0x7fffda, 23), (0x7fffdb, 23), (0x7fffdc, 23),
    (0x7fffdd, 23), (0x7fffde, 23), (0xffffeb, 24), (0x7fffdf, 23),
    (0xffffec, 24), (0xffffed, 24), (0x3fffd7, 22), (0x7fffe0, 23),
    (0xffffee, 24), (0x7fffe1, 23), (0x7fffe2, 23), (0x7fffe3, 23),
    (0x7fffe4, 23), (0x1fffdc, 21), (0x3fffd8, 22), (0x7fffe5, 23),
    (0x3fffd9, 22), (0x7fffe6, 23), (0x7fffe7, 23), (0xffffef, 24),
    (0x3fffda, 22), (0x1fffdd, 21), (0xfffe9, 20), (0x3fffdb, 22),
    (0x3fffdc, 22), (0x7fffe8, 23), (0x7fffe9, 23), (0x1fffde, 21),
    (0x7fffea, 23), (0x3fffdd, 22), (0x3fffde, 22), (0xfffff0, 24),
    (0x1fffdf, 21), (0x3fffdf, 22), (0x7fffeb, 23), (0x7fffec, 23),
    (0x1fffe0, 21), (0x1fffe1, 21), (0x3fffe0, 22), (0x1fffe2, 21),
    (0x7fffed, 23), (0x3fffe1, 22), (0x7fffee, 23), (0x7fffef, 23),
    (0xfffea, 20), (0x3fffe2, 22), (0x3fffe3, 22), (0x3fffe4, 22),
    (0x7ffff0, 23), (0x3fffe5, 22), (0x3fffe6, 22), (0x7ffff1, 23),
    (0x3ffffe0, 26), (0x3ffffe1, 26), (0xfffeb, 20), (0x7fff1, 19),
    (0x3fffe7, 22), (0x7ffff2, 23), (0x3fffe8, 22), (0x1ffffec, 25),
    (0x3ffffe2, 26), (0x3ffffe3, 26), (0x3ffffe4, 26), (0x7ffffde, 27),
    (0x7ffffdf, 27), (0x3ffffe5, 26), (0xfffff1, 24), (0x1ffffed, 25),
    (0x7fff2, 19), (0x1fffe3, 21), (0x3ffffe6, 26), (0x7ffffe0, 27),
    (0x7ffffe1, 27), (0x3ffffe7, 26), (0x7ffffe2, 27), (0xfffff2, 24),
    (0x1fffe4, 21), (0x1fffe5, 21), (0x3ffffe8, 26), (0x3ffffe9, 26),
    (0xffffffd, 28), (0x7ffffe3, 27), (0x7ffffe4, 27), (0x7ffffe5, 27),
    (0xfffec, 20), (0xfffff3, 24), (0xfffed, 20), (0x1fffe6, 21),
    (0x3fffe9, 22), (0x1fffe7, 21), (0x1fffe8, 21), (0x7ffff3, 23),
    (0x3fffea, 22), (0x3fffeb, 22), (0x1ffffee, 25), (0x1ffffef, 25),
    (0xfffff4, 24), (0xfffff5, 24), (0x3ffffea, 26), (0x7ffff4, 23),
    (0x3ffffeb, 26), (0x7ffffe6, 27), (0x3ffffec, 26), (0x3ffffed, 26),
    (0x7ffffe7, 27), (0x7ffffe8, 27), (0x7ffffe9, 27), (0x7ffffea, 27),
    (0x7ffffeb, 27), (0xffffffe, 28), (0x7ffffec, 27), (0x7ffffed, 27),
    (0x7ffffee, 27), (0x7ffffef, 27), (0x7fffff0, 27), (0x3ffffee, 26),
    (0x3fffffff, 30),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn hpack_decodes_static_and_literal_headers() {
        let mut dyn_table = Vec::new();
        // 0x88 = :status: 200 (index 8)
        // 0x00, 0x0c, "content-type", 0x09, "text/html"
        let mut block = vec![0x88, 0x00, 12];
        block.extend_from_slice(b"content-type");
        block.push(9);
        block.extend_from_slice(b"text/html");

        let headers = decode_hpack_block(&block, &mut dyn_table).unwrap();
        assert_eq!(headers[0], (":status".to_string(), "200".to_string()));
        assert_eq!(headers[1], ("content-type".to_string(), "text/html".to_string()));
    }

    #[test]
    fn frame_round_trip() {
        let mut buf = Vec::new();
        let f = H2Frame {
            ty: FRAME_DATA,
            flags: FLAG_END_STREAM,
            stream_id: 1,
            payload: b"hello h2".to_vec(),
        };
        write_frame(&mut buf, &f).unwrap();
        let mut cur = Cursor::new(buf);
        let decoded = read_frame(&mut cur).unwrap();
        assert_eq!(decoded.ty, FRAME_DATA);
        assert_eq!(decoded.flags, FLAG_END_STREAM);
        assert_eq!(decoded.stream_id, 1);
        assert_eq!(decoded.payload, b"hello h2");
    }
}
