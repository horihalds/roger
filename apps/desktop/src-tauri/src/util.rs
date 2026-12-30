pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex_exact(raw: &str, expected_bytes: usize, field: &str) -> Result<Vec<u8>, String> {
    if raw.len() != expected_bytes * 2 {
        return Err(format!(
            "{field} must be {} hex characters",
            expected_bytes * 2
        ));
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(expected_bytes);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0]).ok_or_else(|| format!("{field} is not valid hex"))?;
        let low = hex_nibble(pair[1]).ok_or_else(|| format!("{field} is not valid hex"))?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
