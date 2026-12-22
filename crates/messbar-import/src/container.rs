//! Containers around the XML: gzip, zip, tar.

use std::borrow::Cow;

use miniz_oxide::inflate::decompress_to_vec_with_limit;

use crate::Error;

/// Largest unpacked document. Real ones stay below 10 MB.
const LIMIT: usize = 256 << 20;

pub fn unpack(data: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    let broken = || Error("Die Datei ist beschädigt oder unvollständig.".into());
    if data.starts_with(&[0x1f, 0x8b]) {
        let body = gzip_body(data).ok_or_else(broken)?;
        return inflate(body).map(Cow::Owned);
    }
    if data.starts_with(b"PK\x03\x04") {
        return zip_document(data).ok_or_else(broken)?.map(Cow::Owned);
    }
    if is_tar(data) {
        return tar_document(data).map(Cow::Borrowed).ok_or_else(broken);
    }
    Ok(Cow::Borrowed(data))
}

fn inflate(body: &[u8]) -> Result<Vec<u8>, Error> {
    decompress_to_vec_with_limit(body, LIMIT)
        .map_err(|_| Error("Die Datei lässt sich nicht entpacken.".into()))
}

/// Deflate stream after the gzip header.
fn gzip_body(d: &[u8]) -> Option<&[u8]> {
    let flags = *d.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]) as usize;
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            at += d.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    d.get(at..)
}

/// First file of a zip archive, located through the central directory.
fn zip_document(d: &[u8]) -> Option<Result<Vec<u8>, Error>> {
    let u16_at = |p: usize| Some(u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?) as usize);
    let u32_at = |p: usize| Some(u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?) as usize);
    let end = d.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let dir = u32_at(end + 16)?;
    if d.get(dir..dir.checked_add(4)?)? != b"PK\x01\x02" {
        return None;
    }
    let (method, size, local) = (u16_at(dir + 10)?, u32_at(dir + 20)?, u32_at(dir + 42)?);
    let start = local + 30 + u16_at(local.checked_add(26)?)? + u16_at(local + 28)?;
    let body = d.get(start..start.checked_add(size)?)?;
    match method {
        0 => Some(Ok(body.to_vec())),
        8 => Some(inflate(body)),
        _ => None,
    }
}

/// Old tar archives have no signature, but every header carries a checksum.
fn is_tar(d: &[u8]) -> bool {
    let Some(h) = d.get(..512) else {
        return false;
    };
    let sum: u32 = h
        .iter()
        .enumerate()
        .map(|(i, &b)| u32::from(if (148..156).contains(&i) { b' ' } else { b }))
        .sum();
    octal(&h[148..156]) == Some(sum as usize)
}

/// Octal number, ended by a space or zero byte.
fn octal(field: &[u8]) -> Option<usize> {
    let s = std::str::from_utf8(field).ok()?;
    let s = s.trim_matches([' ', '\0']);
    usize::from_str_radix(s.split([' ', '\0']).next()?, 8).ok()
}

/// The `.udm` document inside a tar archive; videos are skipped.
fn tar_document(d: &[u8]) -> Option<&[u8]> {
    let mut at = 0;
    while let Some(h) = d.get(at..at + 512) {
        let name = &h[..100];
        let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(100)];
        if name.is_empty() {
            return None;
        }
        let size = octal(&h[124..136])?;
        let body = at + 512;
        if name.ends_with(b".udm") {
            return d.get(body..body.checked_add(size)?);
        }
        at = body.checked_add(size.checked_next_multiple_of(512)?)?;
    }
    None
}
